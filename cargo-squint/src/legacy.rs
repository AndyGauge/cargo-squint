//! Detectors for idioms that predate Rust 1.50: the long tail of "write it the
//! way Rust has let you for years". Same contract as `rewrite.rs`: match syntax,
//! never types, and build rewrites from slices of the original source.
//!
//! These are all `dangerous` unless noted in `rules/walk.toml`: without types, a
//! method named `filter` or `unwrap_or` might not be the std one, so `--dangerous`
//! lets `cargo check` have the last word.

use crate::rewrite::{INTS, cfg_boolean, is_diverging};
use crate::scan::{Edit, Scanner, is_int, is_tight, mentions};
use proc_macro2::LineColumn;
use syn::spanned::Spanned;
use syn::visit::Visit;
use syn::{BinOp, Expr, Lit, Member, Pat, Stmt, Type};

const EMPTY: [&str; 7] = [
    "Vec", "String", "HashMap", "HashSet", "BTreeMap", "BTreeSet", "VecDeque",
];

fn tokens(e: &impl quote::ToTokens) -> String {
    e.to_token_stream().to_string()
}

fn strip_parens(e: &Expr) -> &Expr {
    match e {
        Expr::Paren(p) => strip_parens(&p.expr),
        e => e,
    }
}

fn single_expr(b: &syn::Block) -> Option<&Expr> {
    match b.stmts.as_slice() {
        [Stmt::Expr(e, None)] => Some(e),
        _ => None,
    }
}

/// A closure body with one level of `{ … }` removed.
fn body_expr(e: &Expr) -> &Expr {
    let e = strip_parens(e);
    match e {
        Expr::Block(b) => single_expr(&b.block).unwrap_or(e),
        _ => e,
    }
}

fn path_idents(e: &Expr) -> Option<Vec<String>> {
    let Expr::Path(p) = e else { return None };
    Some(p.path.segments.iter().map(|s| s.ident.to_string()).collect())
}

/// Does `e` leave its enclosing function or loop (`?`, `try!`, `return`, `break`, `continue`)?
/// Moving such an expression into a closure changes what it returns from.
fn escapes(e: &Expr) -> bool {
    struct Find(bool);
    impl<'ast> Visit<'ast> for Find {
        fn visit_expr(&mut self, e: &'ast Expr) {
            match e {
                Expr::Try(_) | Expr::Return(_) | Expr::Break(_) | Expr::Continue(_) => self.0 = true,
                Expr::Macro(m) if m.mac.path.is_ident("try") => self.0 = true,
                // a nested closure or fn keeps its own control flow
                Expr::Closure(_) => return,
                _ => {}
            }
            syn::visit::visit_expr(self, e);
        }
    }
    let mut f = Find(false);
    f.visit_expr(e);
    f.0
}

fn is_ident(e: &Expr, name: &str) -> bool {
    matches!(e, Expr::Path(p) if p.path.is_ident(name))
}

/// `Vec::new()`, `String::new()`, `Default::default()`, `T::default()`.
fn is_default_call(e: &Expr) -> bool {
    let Expr::Call(c) = e else { return false };
    let Some(segs) = path_idents(&c.func) else {
        return false;
    };
    c.args.is_empty()
        && match segs.as_slice() {
            [.., last] if last == "default" => true,
            [.., ty, last] if last == "new" => EMPTY.contains(&ty.as_str()),
            _ => false,
        }
}

/// `Vec::new`, `String::new`, `Default::default` passed as a function.
fn is_default_fn(e: &Expr) -> bool {
    let Some(segs) = path_idents(e) else {
        return false;
    };
    match segs.as_slice() {
        [.., last] if last == "default" => segs.len() > 1,
        [.., ty, last] if last == "new" => EMPTY.contains(&ty.as_str()),
        _ => false,
    }
}

/// A function or closure that returns the default value: `Vec::new`, `|| Vec::new()`.
fn is_default_thunk(e: &Expr) -> bool {
    if is_default_fn(e) {
        return true;
    }
    matches!(e, Expr::Closure(c) if c.inputs.is_empty() && is_default_call(body_expr(&c.body)))
}

fn is_zero_lit(e: &Expr) -> bool {
    match e {
        Expr::Lit(l) => match &l.lit {
            Lit::Int(i) => i.base10_parse::<u64>().ok() == Some(0),
            Lit::Float(f) => f.base10_parse::<f64>().ok() == Some(0.0),
            Lit::Bool(b) => !b.value,
            _ => false,
        },
        _ => false,
    }
}

/// `Some(p)` / `Ok(p)`: a one-field tuple-struct pattern named `name`.
fn is_ctor(p: &Pat, name: &str) -> bool {
    matches!(p, Pat::TupleStruct(ts) if ts.path.is_ident(name) && ts.elems.len() == 1)
}

impl<'a> Scanner<'a> {
    fn paren_if_loose(&self, e: &Expr) -> String {
        if is_tight(e) {
            self.src_of(e).to_owned()
        } else {
            format!("({})", self.src_of(e))
        }
    }

    fn edit_offsets(&self, start: usize, end: usize, new: impl Into<String>) -> Edit {
        Edit {
            path: self.path.to_path_buf(),
            start,
            end,
            old: self.text[start..end].to_owned(),
            new: new.into(),
        }
    }

    // ------------------------------------------------------------ operators

    pub fn legacy_binary(&mut self, b: &syn::ExprBinary) {
        // `x.len() == 0` → `x.is_empty()`
        if let Expr::MethodCall(m) = &*b.left
            && m.method == "len"
            && m.args.is_empty()
        {
            let empty = match b.op {
                BinOp::Eq(_) | BinOp::Le(_) if is_int(&b.right, 0) => Some(true),
                BinOp::Lt(_) if is_int(&b.right, 1) => Some(true),
                BinOp::Ne(_) | BinOp::Gt(_) if is_int(&b.right, 0) => Some(false),
                BinOp::Ge(_) if is_int(&b.right, 1) => Some(false),
                _ => None,
            };
            if let Some(empty) = empty {
                let neg = if empty { "" } else { "!" };
                let new = format!("{neg}{}.is_empty()", self.paren_if_loose(&m.receiver));
                self.pattern("len-zero", m.method.span(), Some(vec![self.replace(b, new)]));
            }
        }
        // `x == None` → `x.is_none()`
        if matches!(b.op, BinOp::Eq(_) | BinOp::Ne(_)) {
            let other = match (is_ident(&b.right, "None"), is_ident(&b.left, "None")) {
                (true, false) => Some(&*b.left),
                (false, true) => Some(&*b.right),
                _ => None,
            };
            if let Some(other) = other {
                let method = if matches!(b.op, BinOp::Eq(_)) {
                    "is_none"
                } else {
                    "is_some"
                };
                let new = format!("{}.{method}()", self.paren_if_loose(other));
                self.pattern("none-compare", b.op.span(), Some(vec![self.replace(b, new)]));
            }
        }
        // `((x % n) + n) % n` → `x.rem_euclid(n)`
        if matches!(b.op, BinOp::Rem(_))
            && let Expr::Paren(outer) = &*b.left
            && let Expr::Binary(add) = &*outer.expr
            && matches!(add.op, BinOp::Add(_))
            && let Expr::Paren(inner) = &*add.left
            && let Expr::Binary(rem) = &*inner.expr
            && matches!(rem.op, BinOp::Rem(_))
            && tokens(&rem.right) == tokens(&add.right)
            && tokens(&add.right) == tokens(&b.right)
        {
            let new = format!(
                "{}.rem_euclid({})",
                self.paren_if_loose(&rem.left),
                self.src_of(&*b.right)
            );
            self.pattern("rem-euclid", b.op.span(), Some(vec![self.replace(b, new)]));
        }
        // `x >= lo && x < hi` → `(lo..hi).contains(&x)`; `x < lo || x > hi` → `!(lo..=hi).contains(&x)`
        if let Some(new) = self.range_contains_text(b) {
            self.pattern("range-contains", b.op.span(), Some(vec![self.replace(b, new)]));
        }
        if matches!(b.op, BinOp::Mul(_)) {
            for (lit, other) in [(&*b.left, &*b.right), (&*b.right, &*b.left)] {
                // `size_of::<u32>() * 8` → `u32::BITS as usize` (1.53)
                if is_int(lit, 8)
                    && let Some(ty) = self.size_of_int(other)
                {
                    // `as usize <` would read as generics: keep it in parentheses there.
                    let next = self.text[self.off(b.span().end())..].trim_start();
                    let new = if next.starts_with('<') {
                        format!("({ty}::BITS as usize)")
                    } else {
                        format!("{ty}::BITS as usize")
                    };
                    self.pattern("int-bits", b.op.span(), Some(vec![self.replace(b, new)]));
                }
                // `2.0 * PI` → `TAU` (1.47)
                if is_two(lit)
                    && let Expr::Path(pi) = strip_parens(other)
                    && let Some(f) = self.resolve_expr_path(other)
                    && let [krate, float, consts, last] = f.iter().map(String::as_str).collect::<Vec<_>>()[..]
                    && matches!(krate, "std" | "core")
                    && matches!(float, "f32" | "f64")
                    && consts == "consts"
                    && last == "PI"
                {
                    let edits = if pi.path.segments.len() == 1 {
                        let (tau, import) = self.import(&format!("{krate}::{float}::consts::TAU"));
                        std::iter::once(self.replace(b, tau)).chain(import).collect()
                    } else {
                        let written = self.src_of(other);
                        vec![self.replace(b, format!("{}TAU", written.strip_suffix("PI").unwrap_or(written)))]
                    };
                    self.pattern("tau", b.op.span(), Some(edits));
                }
            }
        }
        // `(a + b - 1) / b` → `a.div_ceil(b)`, `(a + 7) / 8` → `a.div_ceil(8)` (1.73)
        if matches!(b.op, BinOp::Div(_))
            && let Expr::Paren(p) = &*b.left
            && let Some(x) = ceil_numerator(&p.expr, &b.right)
        {
            let new = format!("{}.div_ceil({})", self.paren_if_loose(x), self.src_of(&*b.right));
            let edits = self.unless_defining("div_ceil", vec![self.replace(b, new)]);
            self.pattern("div-ceil", b.op.span(), edits);
        }
        // `63 - x.leading_zeros()` → `x.ilog2()` (1.67). No fix: `31 - x.leading_zeros()` on a
        // `u64` compiles too, and means something else.
        if matches!(b.op, BinOp::Sub(_))
            && [7, 15, 31, 63, 127].iter().any(|n| is_int(&b.left, *n))
            && let Expr::MethodCall(m) = &*b.right
            && m.method == "leading_zeros"
            && m.args.is_empty()
        {
            self.pattern("ilog2", b.op.span(), None);
        }
    }

    /// `OpenOptions::new()` / `File::options()` with exactly `.write(true)` and `.create_new(true)`
    /// (and maybe `.create(true)`, which `create_new` overrides), in any order.
    fn is_create_new_chain(&self, mut e: &Expr) -> bool {
        let mut calls = Vec::new();
        while let Expr::MethodCall(m) = e {
            let on = matches!(m.args.first(), Some(Expr::Lit(l)) if matches!(l.lit, Lit::Bool(ref b) if b.value));
            if m.args.len() != 1 || !on || !matches!(m.method.to_string().as_str(), "write" | "create_new" | "create") {
                return false;
            }
            calls.push(m.method.to_string());
            e = &m.receiver;
        }
        let Expr::Call(root) = e else { return false };
        let rooted = root.args.is_empty()
            && self.resolve_expr_path(&root.func).is_some_and(|f| {
                f == ["std", "fs", "OpenOptions", "new"] || f == ["std", "fs", "File", "options"]
            });
        rooted && calls.iter().any(|c| c == "write") && calls.iter().any(|c| c == "create_new")
    }

    /// `writeln!(io::stderr(), "…", x)` → `eprintln!("…", x)`; `write!` → `eprint!`, and
    /// `io::stdout()` → `println!` / `print!`.
    fn eprint_text(&self, mac: &syn::Macro) -> Option<String> {
        let name = mac.path.get_ident()?.to_string();
        let line = match name.as_str() {
            "writeln" => "ln",
            "write" => "",
            _ => return None,
        };
        let args = mac
            .parse_body_with(syn::punctuated::Punctuated::<Expr, syn::Token![,]>::parse_terminated)
            .ok()?;
        let target = match args.first()? {
            Expr::Reference(r) if r.mutability.is_some() => &*r.expr,
            e => e,
        };
        let Expr::Call(c) = target else { return None };
        let stream = match self.resolve_expr_path(&c.func)?.iter().map(String::as_str).collect::<Vec<_>>()[..] {
            ["std", "io", "stderr"] => "e",
            ["std", "io", "stdout"] => "",
            _ => return None,
        };
        if !c.args.is_empty() || (line.is_empty() && args.len() < 2) {
            return None;
        }
        let rest = match args.iter().nth(1) {
            Some(fmt) => self.text[self.off(fmt.span().start())..self.off(mac.tokens.span().end())].trim_end(),
            None => "",
        };
        Some(format!("{stream}print{line}!({rest})"))
    }

    /// `s.iter().position(p).map(|i| (&s[..i], &s[i + 1..]))` → `s.split_once(p)`, and
    /// `rposition` → `rsplit_once`.
    fn split_once_text(&self, m: &syn::ExprMethodCall) -> Option<String> {
        let Expr::MethodCall(pos) = &*m.receiver else { return None };
        let Expr::MethodCall(iter) = &*pos.receiver else { return None };
        let method = match pos.method.to_string().as_str() {
            "position" => "split_once",
            "rposition" => "rsplit_once",
            _ => return None,
        };
        if iter.method != "iter" || !iter.args.is_empty() || pos.args.len() != 1 {
            return None;
        }
        let Expr::Closure(c) = &m.args[0] else { return None };
        let [Pat::Ident(i)] = c.inputs.iter().collect::<Vec<_>>()[..] else { return None };
        let Expr::Tuple(t) = body_expr(&c.body) else { return None };
        let [head, rest] = t.elems.iter().collect::<Vec<_>>()[..] else { return None };
        let s = tokens(&iter.receiver);
        let i = i.ident.to_string();
        let slice = |e: &Expr, want: &str| {
            matches!(e, Expr::Reference(r) if r.mutability.is_none()
                && matches!(&*r.expr, Expr::Index(x) if tokens(&x.expr) == s && tokens(&x.index).replace(' ', "") == want))
        };
        (slice(head, &format!("..{i}")) && slice(rest, &format!("{i}+1..")))
            .then(|| format!("{}.{method}({})", self.paren_if_loose(&iter.receiver), self.src_of(&pos.args[0])))
    }

    /// No fix inside a function named like the replacement: that's how the replacement is
    /// often defined (`fn flatten(..) { ..flat_map(|n| n) }`), and the fix would call itself.
    fn unless_defining(&self, replacement: &str, edits: Vec<Edit>) -> Option<Vec<Edit>> {
        (self.fn_name.as_deref() != Some(replacement)).then_some(edits)
    }

    /// `size_of::<u32>()` (any `mem::`/`std::mem::` prefix) → `u32`.
    fn size_of_int(&self, e: &Expr) -> Option<String> {
        let Expr::Call(c) = strip_parens(e) else { return None };
        let Expr::Path(p) = &*c.func else { return None };
        let f = self.resolve_expr_path(&c.func)?;
        let known = matches!(f.iter().map(String::as_str).collect::<Vec<_>>()[..], ["std" | "core", "mem", "size_of"] | ["size_of"]);
        let syn::PathArguments::AngleBracketed(args) = &p.path.segments.last()?.arguments else { return None };
        let [syn::GenericArgument::Type(Type::Path(ty))] = args.args.iter().collect::<Vec<_>>()[..] else { return None };
        let ty = ty.path.get_ident()?.to_string();
        (known && c.args.is_empty() && INTS.contains(&ty.as_str())).then_some(ty)
    }

    fn range_contains_text(&self, b: &syn::ExprBinary) -> Option<String> {
        let (Expr::Binary(l), Expr::Binary(r)) = (&*b.left, &*b.right) else {
            return None;
        };
        let (l, r) = (bound_of(l)?, bound_of(r)?);
        if l.x != r.x || l.below == r.below {
            return None;
        }
        // `below`: the side reading `x < v` / `x <= v`.
        let (below, above) = if l.below { (l, r) } else { (r, l) };
        let x = self.src_of(below.x_expr);
        let (lo, hi) = (self.src_of(above.value), self.src_of(below.value));
        match b.op {
            // x >= lo && x < hi  (or x <= hi)
            BinOp::And(_) if above.inclusive => {
                let dots = if below.inclusive { "..=" } else { ".." };
                Some(format!("({lo}{dots}{hi}).contains(&{x})"))
            }
            // x < lo || x > hi
            BinOp::Or(_) if !below.inclusive && !above.inclusive => {
                let (lo, hi) = (self.src_of(below.value), self.src_of(above.value));
                Some(format!("!({lo}..={hi}).contains(&{x})"))
            }
            _ => None,
        }
    }

    // ------------------------------------------------------------ method calls

    /// The method detectors whose shape goes past the method name and argument count (in the
    /// `match` below, they'd need `if let` guards, which need Rust 1.95). True when one fired.
    fn method_shapes(&mut self, m: &syn::ExprMethodCall, name: &str) -> bool {
        let tail = |s: &Self, from: LineColumn, new: String| vec![s.edit(from, m.span().end(), new)];
        let args = m.args.len();
        // `r.unwrap_or_else(|e| match e {})` → `r.into_ok()` (1.101)
        if (name, args) == ("unwrap_or_else", 1)
            && let Expr::Closure(c) = &m.args[0]
            && let [Pat::Ident(e)] = c.inputs.iter().collect::<Vec<_>>().as_slice()
            && is_empty_match(body_expr(&c.body), &e.ident.to_string())
        {
            let edits = tail(self, m.method.span().start(), "into_ok()".into());
            self.pattern("into-ok", m.method.span(), Some(edits));
            return true;
        }
        // `s.iter().position(p).map(|i| (&s[..i], &s[i + 1..]))` → `s.split_once(p)` (1.101)
        if (name, args) == ("map", 1)
            && let Some(new) = self.split_once_text(m)
        {
            self.pattern("slice-split-once", m.method.span(), Some(vec![self.replace(m, new)]));
            return true;
        }
        // `m.into_iter().map(|(k, _)| k)` → `m.into_keys()` (1.54)
        if (name, args) == ("map", 1)
            && let Some((into_iter, new)) = into_keys_call(m)
            && self.declared_map(&into_iter.receiver)
        {
            let edits = tail(self, into_iter.method.span().start(), format!("{new}()"));
            self.pattern("map-into-keys", into_iter.method.span(), Some(edits));
            return true;
        }
        // `.filter_map(f).next()` → `.find_map(f)` (1.30)
        if (name, args) == ("next", 0)
            && let Expr::MethodCall(f) = &*m.receiver
            && f.method == "filter_map"
            && f.args.len() == 1
        {
            let new = format!("find_map({})", self.src_of(&f.args[0]));
            let edits = self.unless_defining("find_map", tail(self, f.method.span().start(), new));
            self.pattern("find-map", f.method.span(), edits);
            return true;
        }
        // `.flat_map(|x| x)` → `.flatten()` (1.29)
        if (name, args) == ("flat_map", 1)
            && let Expr::Closure(c) = &m.args[0]
            && let [Pat::Ident(p)] = c.inputs.iter().collect::<Vec<_>>().as_slice()
            && is_ident(body_expr(&c.body), &p.ident.to_string())
        {
            let edits = self.unless_defining("flatten", tail(self, m.method.span().start(), "flatten()".into()));
            self.pattern("flat-map-identity", m.method.span(), edits);
            return true;
        }
        // `f.seek(SeekFrom::Current(0))` → `f.stream_position()` (1.51)
        if (name, args) == ("seek", 1)
            && let Expr::Call(c) = &m.args[0]
            && c.args.len() == 1
            && is_int(&c.args[0], 0)
            && self.resolve_expr_path(&c.func).is_some_and(|f| f == ["std", "io", "SeekFrom", "Current"])
        {
            let s = m.span().start();
            // An async `seek(..).await` may be a trait without `stream_position`.
            if !self.awaited.contains(&(s.line, s.column)) {
                let edits = tail(self, m.method.span().start(), "stream_position()".into());
                let edits = self.unless_defining("stream_position", edits);
                self.pattern("stream-position", m.method.span(), edits);
            }
            return true;
        }
        if matches!(name, "unwrap" | "expect") {
            // `writeln!(io::stderr(), …).unwrap()` → `eprintln!(…)` (1.19)
            if let Expr::Macro(mac) = &*m.receiver
                && let Some(new) = self.eprint_text(&mac.mac)
            {
                self.pattern("eprintln", mac.mac.path.span(), Some(vec![self.replace(m, new)]));
                return true;
            }
            // `CStr::from_bytes_with_nul(b"foo\0").unwrap()` → `c"foo"` (1.77)
            if let Expr::Call(c) = &*m.receiver
                && self.c_str_call(c) == Some(false)
            {
                let s = c.span().start();
                self.handled.insert((s.line, s.column));
                let edits = self.c_str_text(&c.args[0]).map(|t| vec![self.replace(m, t)]);
                self.pattern("c-str-literal", c.func.span(), edits);
                return true;
            }
        }
        false
    }

    pub fn legacy_method(&mut self, m: &syn::ExprMethodCall, name: &str) {
        if self.method_shapes(m, name) {
            return;
        }
        let tail = |s: &Self, from: LineColumn, new: String| vec![s.edit(from, m.span().end(), new)];
        match (name, m.args.len()) {
            // `o.get_or_insert_with(Default::default)` → `o.get_or_insert_default()` (1.83)
            ("get_or_insert_with", 1) if is_default_fn(&m.args[0]) => {
                let edits = tail(self, m.method.span().start(), "get_or_insert_default()".into());
                let edits = self.unless_defining("get_or_insert_default", edits);
                self.pattern("get-or-insert-default", m.method.span(), edits);
            }
            // `OpenOptions::new().write(true).create_new(true).open(p)` → `File::create_new(p)` (1.77)
            ("open", 1) if self.is_create_new_chain(&m.receiver) => {
                let (file, import) = self.import("std::fs::File");
                let new = format!("{file}::create_new({})", self.src_of(&m.args[0]));
                let edits = std::iter::once(self.replace(m, new)).chain(import).collect();
                let edits = self.unless_defining("create_new", edits);
                self.pattern("file-create-new", m.method.span(), edits);
            }
            ("next", 0) => {
                if let Expr::MethodCall(f) = &*m.receiver
                    && f.method == "filter"
                    && f.args.len() == 1
                {
                    let new = format!("find({})", self.src_of(&f.args[0]));
                    let edits = tail(self, f.method.span().start(), new);
                    self.pattern("filter-next", f.method.span(), Some(edits));
                }
            }
            ("flatten", 0) => {
                if let Expr::MethodCall(f) = &*m.receiver
                    && f.method == "map"
                    && f.args.len() == 1
                {
                    let new = format!("flat_map({})", self.src_of(&f.args[0]));
                    let edits = tail(self, f.method.span().start(), new);
                    self.pattern("map-flatten", f.method.span(), Some(edits));
                }
            }
            ("filter_map", 1) => {
                if let Expr::Closure(c) = &m.args[0]
                    && let [Pat::Ident(p)] = c.inputs.iter().collect::<Vec<_>>().as_slice()
                    && is_ident(body_expr(&c.body), &p.ident.to_string())
                {
                    let edits = tail(self, m.method.span().start(), "flatten()".into());
                    self.pattern("filter-map-identity", m.method.span(), Some(edits));
                }
            }
            ("map", 1) => {
                if let Expr::Closure(c) = &m.args[0]
                    && c.inputs.len() == 1
                {
                    let body = body_expr(&c.body);
                    let (copied, cloned) = match (&c.inputs[0], body) {
                        (Pat::Ident(p), Expr::MethodCall(mc))
                            if mc.method == "clone"
                                && mc.args.is_empty()
                                && is_ident(&mc.receiver, &p.ident.to_string()) =>
                        {
                            (false, true)
                        }
                        (Pat::Ident(p), Expr::Unary(u))
                            if matches!(u.op, syn::UnOp::Deref(_))
                                && is_ident(&u.expr, &p.ident.to_string()) =>
                        {
                            (true, false)
                        }
                        (Pat::Reference(r), body) => match &*r.pat {
                            Pat::Ident(p) if is_ident(body, &p.ident.to_string()) => (true, false),
                            _ => (false, false),
                        },
                        _ => (false, false),
                    };
                    if cloned {
                        let edits = tail(self, m.method.span().start(), "cloned()".into());
                        self.pattern("cloned", m.method.span(), Some(edits));
                    } else if copied {
                        let edits = tail(self, m.method.span().start(), "copied()".into());
                        self.pattern("copied", m.method.span(), Some(edits));
                    }
                }
            }
            // `map_or(Default::default(), f)` → `map_or_default(f)` (1.98)
            ("map_or", 2) if is_default_call(&m.args[0]) => {
                let new = format!("map_or_default({})", self.src_of(&m.args[1]));
                let edits = tail(self, m.method.span().start(), new);
                self.pattern("map-or-default", m.method.span(), Some(edits));
            }
            ("map_or_else", 2) if is_default_thunk(&m.args[0]) => {
                let new = format!("map_or_default({})", self.src_of(&m.args[1]));
                let edits = tail(self, m.method.span().start(), new);
                self.pattern("map-or-default", m.method.span(), Some(edits));
            }
            ("unwrap_or", 1) if is_default_call(&m.args[0]) => {
                let edits = tail(self, m.method.span().start(), "unwrap_or_default()".into());
                self.pattern("unwrap-or-default", m.method.span(), Some(edits));
            }
            ("unwrap_or_else", 1) if is_default_thunk(&m.args[0]) => {
                let edits = tail(self, m.method.span().start(), "unwrap_or_default()".into());
                self.pattern("unwrap-or-default", m.method.span(), Some(edits));
            }
            ("or_insert_with", 1) | ("or_insert", 1) => {
                let is_entry = matches!(&*m.receiver, Expr::MethodCall(e) if e.method == "entry" && e.args.len() == 1);
                let arg = &m.args[0];
                let default = if name == "or_insert" {
                    is_default_call(arg) || is_zero_lit(arg)
                } else {
                    is_default_thunk(arg)
                };
                if is_entry && default {
                    let edits = tail(self, m.method.span().start(), "or_default()".into());
                    self.pattern("or-default", m.method.span(), Some(edits));
                }
            }
            ("and_then", 1) => {
                if let Expr::Closure(c) = &m.args[0]
                    && let Expr::Call(call) = body_expr(&c.body)
                    && call.args.len() == 1
                    && (is_ident(&call.func, "Some") || is_ident(&call.func, "Ok"))
                    && !escapes(&call.args[0])
                {
                    let edits = vec![
                        self.replace(&m.method, "map"),
                        self.replace(body_expr(&c.body), self.src_of(&call.args[0])),
                    ];
                    self.pattern("and-then-some", m.method.span(), Some(edits));
                }
            }
            ("max" | "min", 1) => {
                if let Expr::MethodCall(inner) = &*m.receiver
                    && inner.args.len() == 1
                    && ((name == "min" && inner.method == "max")
                        || (name == "max" && inner.method == "min"))
                {
                    let (lo, hi) = if name == "min" {
                        (&inner.args[0], &m.args[0])
                    } else {
                        (&m.args[0], &inner.args[0])
                    };
                    let new = format!(
                        "{}.clamp({}, {})",
                        self.paren_if_loose(&inner.receiver),
                        self.src_of(lo),
                        self.src_of(hi)
                    );
                    self.pattern("clamp", inner.method.span(), Some(vec![self.replace(m, new)]));
                }
            }
            ("take", 1) => {
                if let Expr::Call(c) = &*m.receiver
                    && c.args.len() == 1
                    && self
                        .resolve_expr_path(&c.func)
                        .is_some_and(|p| matches!(p.as_slice(), [a, b, c] if matches!(a.as_str(), "std" | "core") && b == "iter" && c == "repeat"))
                {
                    let func = self.src_of(&c.func);
                    let name = match func.strip_suffix("repeat") {
                        Some(p) if !p.is_empty() => format!("{p}repeat_n"),
                        _ => "std::iter::repeat_n".to_owned(),
                    };
                    let new = format!(
                        "{name}({}, {})",
                        self.src_of(&c.args[0]),
                        self.src_of(&m.args[0])
                    );
                    self.pattern("repeat-n", c.func.span(), Some(vec![self.replace(m, new)]));
                }
            }
            ("sort_by" | "sort_unstable_by" | "max_by" | "min_by", 1) => {
                if let Expr::Closure(c) = &m.args[0]
                    && c.inputs.len() == 2
                    && let Expr::MethodCall(un) = body_expr(&c.body)
                    && un.method == "unwrap"
                    && matches!(&*un.receiver, Expr::MethodCall(pc) if pc.method == "partial_cmp" && pc.args.len() == 1)
                {
                    self.pattern("total-cmp", m.method.span(), None);
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ calls

    pub fn legacy_call(&mut self, c: &syn::ExprCall) {
        let Some(f) = self.resolve_expr_path(&c.func) else {
            return;
        };
        let f: Vec<&str> = f.iter().map(String::as_str).collect();
        // `Duration::from_secs(0)` / `Duration::new(0, 0)` → `Duration::ZERO`
        if let ["std" | "core", "time", "Duration", ctor] = f.as_slice() {
            let zero = match (*ctor, c.args.len()) {
                ("from_secs" | "from_millis" | "from_micros" | "from_nanos", 1) => {
                    is_int(&c.args[0], 0)
                }
                ("new", 2) => is_int(&c.args[0], 0) && is_int(&c.args[1], 0),
                _ => false,
            };
            if zero {
                let func = self.src_of(&c.func);
                let edits = func
                    .rsplit_once("::")
                    .map(|(ty, _)| vec![self.replace(c, format!("{ty}::ZERO"))]);
                self.pattern("duration-zero", c.func.span(), edits);
            }
        }
        // `Ipv4Addr::new(127, 0, 0, 1)` → `Ipv4Addr::LOCALHOST` (1.30)
        if let ["std" | "core", "net", ty @ ("Ipv4Addr" | "Ipv6Addr"), "new"] = f.as_slice() {
            let octets: Option<Vec<u64>> = c.args.iter().map(int_value).collect();
            let name = match (*ty, octets.as_deref()) {
                ("Ipv4Addr", Some([127, 0, 0, 1])) | ("Ipv6Addr", Some([0, 0, 0, 0, 0, 0, 0, 1])) => {
                    Some("LOCALHOST")
                }
                ("Ipv4Addr", Some([0, 0, 0, 0])) | ("Ipv6Addr", Some([0, 0, 0, 0, 0, 0, 0, 0])) => {
                    Some("UNSPECIFIED")
                }
                ("Ipv4Addr", Some([255, 255, 255, 255])) => Some("BROADCAST"),
                _ => None,
            };
            if let Some(name) = name {
                let func = self.src_of(&c.func);
                let edits = func
                    .rsplit_once("::")
                    .map(|(ty, _)| vec![self.replace(c, format!("{ty}::{name}"))]);
                self.pattern("ip-constants", c.func.span(), edits);
            }
        }
        // A `CStr` call the `unwrap` or `unsafe` around it didn't rewrite: `…?`, `.ok()`.
        let s = c.span().start();
        if self.c_str_call(c).is_some() && !self.handled.contains(&(s.line, s.column)) {
            self.pattern("c-str-literal", c.func.span(), None);
        }
    }

    /// `#[cfg(any())]` → `#[cfg(false)]`, `#[cfg_attr(all(), …)]` → `#[cfg_attr(true, …)]` (1.88)
    pub fn legacy_attr(&mut self, attr: &syn::Attribute) {
        let syn::Meta::List(list) = &attr.meta else { return };
        let span = list.tokens.span();
        let (start, end) = (self.off(span.start()), self.off(span.end()));
        let pred_end = if attr.path().is_ident("cfg") {
            end
        } else if attr.path().is_ident("cfg_attr") {
            // the predicate ends at the first top-level comma
            let mut depth = 0i32;
            let Some(comma) = self.text[start..end].char_indices().find_map(|(i, c)| {
                match c {
                    '(' | '[' | '{' => depth += 1,
                    ')' | ']' | '}' => depth -= 1,
                    ',' if depth == 0 => return Some(i),
                    _ => {}
                }
                None
            }) else {
                return;
            };
            start + comma
        } else {
            return;
        };
        if let Some(new) = cfg_boolean(&self.text[start..pred_end]) {
            let trimmed = self.text[start..pred_end].trim_end();
            let edits = vec![self.edit_offsets(start, start + trimmed.len(), new)];
            self.pattern("cfg-boolean", attr.path().span(), Some(edits));
        }
    }

    /// `a...b` in a pattern → `a..=b` (`...` warns since 1.37, an error in edition 2021).
    pub fn legacy_range(&mut self, r: &syn::ExprRange) {
        if let syn::RangeLimits::Closed(dots) = &r.limits
            && self.src(dots.span()) == "..."
        {
            let edits = vec![self.edit(dots.span().start(), dots.span().end(), "..=")];
            self.pattern("dotdotdot-range", dots.span(), Some(edits));
        }
    }

    /// `unsafe { CStr::from_bytes_with_nul_unchecked(b"foo\0") }` → `c"foo"` (1.77)
    pub fn legacy_unsafe(&mut self, u: &syn::ExprUnsafe) {
        if let Some(Expr::Call(c)) = single_expr(&u.block)
            && self.c_str_call(c) == Some(true)
        {
            let s = c.span().start();
            self.handled.insert((s.line, s.column));
            let edits = self.c_str_text(&c.args[0]).map(|t| vec![self.replace(u, t)]);
            self.pattern("c-str-literal", c.func.span(), edits);
        }
    }

    /// `CStr::from_bytes_with_nul(lit)`: `Some(false)`; the `_unchecked` one: `Some(true)`.
    fn c_str_call(&self, c: &syn::ExprCall) -> Option<bool> {
        let f = self.resolve_expr_path(&c.func)?;
        let f: Vec<&str> = f.iter().map(String::as_str).collect();
        let unchecked = match f.as_slice() {
            ["std" | "core", .., "CStr", "from_bytes_with_nul"] => false,
            ["std" | "core", .., "CStr", "from_bytes_with_nul_unchecked"] => true,
            _ => return None,
        };
        let lit = matches!(c.args.first(), Some(Expr::Lit(l)) if matches!(l.lit, Lit::ByteStr(_)));
        (c.args.len() == 1 && lit).then_some(unchecked)
    }

    /// The file declares `e` (a variable or field) as a map: `e: HashMap<…>`, `e: &BTreeMap<…>`,
    /// `let e = HashMap::new()`. A `Vec` of pairs has no `into_keys`, and syntax can't tell.
    fn declared_map(&self, e: &Expr) -> bool {
        let name = match strip_parens(e) {
            Expr::Path(p) => p.path.get_ident().map(|i| i.to_string()),
            Expr::Field(f) => match &f.member {
                Member::Named(i) => Some(i.to_string()),
                Member::Unnamed(_) => None,
            },
            _ => None,
        };
        let Some(name) = name else { return false };
        let is_map = |rest: &str| {
            let rest = rest.trim_start().trim_start_matches('&').trim_start();
            let rest = rest.strip_prefix("mut ").unwrap_or(rest).trim_start();
            let ty: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':').collect();
            let ty = ty.rsplit("::").find(|s| !s.is_empty()).unwrap_or("");
            ty.ends_with("HashMap") || ty.ends_with("BTreeMap") || ty == "IndexMap"
        };
        let ident = |c: char| c.is_alphanumeric() || c == '_';
        self.text.match_indices(name.as_str()).any(|(i, _)| {
            let after = &self.text[i + name.len()..];
            if self.text[..i].chars().next_back().is_some_and(ident) || after.chars().next().is_some_and(ident) {
                return false;
            }
            let after = after.trim_start();
            if let Some(ty) = after.strip_prefix(':').filter(|t| !t.starts_with(':')) {
                return is_map(ty);
            }
            after.strip_prefix('=').filter(|t| !t.starts_with('=')).is_some_and(is_map)
        })
    }

    /// `b"foo\0"` → `c"foo"`, when the trailing NUL is the only one. Escapes carry over.
    fn c_str_text(&self, e: &Expr) -> Option<String> {
        let Expr::Lit(syn::ExprLit { lit: Lit::ByteStr(b), .. }) = e else {
            return None;
        };
        let value = b.value();
        let (Some(0), false) = (value.last(), value[..value.len().saturating_sub(1)].contains(&0)) else {
            return None;
        };
        // A raw `br"…"` can't spell the NUL as an escape: leave it.
        let body = self.src_of(e).strip_prefix("b\"")?;
        let body = body.strip_suffix("\\0\"").or_else(|| body.strip_suffix("\\x00\""))?;
        Some(format!("c\"{body}\""))
    }

    // ------------------------------------------------------------ if / match / loop

    pub fn legacy_if(&mut self, i: &syn::ExprIf) {
        self.manual_strip(i);
        // `if a > b { a - b } else { b - a }` → `a.abs_diff(b)` (1.60). No fix: floats have no
        // `abs_diff`, and on signed integers it returns the unsigned type.
        if let (Expr::Binary(cond), Some((_, els))) = (&*i.cond, &i.else_branch)
            && let (Some(Expr::Binary(then)), Expr::Block(els)) = (single_expr(&i.then_branch), &**els)
            && let Some(Expr::Binary(other)) = single_expr(&els.block)
            && matches!((then.op, other.op), (BinOp::Sub(_), BinOp::Sub(_)))
            && is_place(&cond.left)
            && is_place(&cond.right)
            && !is_float_lit(&cond.left)
            && !is_float_lit(&cond.right)
        {
            let (a, b) = (tokens(&cond.left), tokens(&cond.right));
            let (big, small) = match cond.op {
                BinOp::Gt(_) | BinOp::Ge(_) => (&a, &b),
                BinOp::Lt(_) | BinOp::Le(_) => (&b, &a),
                _ => (&a, &a),
            };
            if big != small
                && tokens(&then.left) == *big
                && tokens(&then.right) == *small
                && tokens(&other.left) == *small
                && tokens(&other.right) == *big
            {
                self.pattern("abs-diff", i.if_token.span, None);
                return;
            }
        }
        // `if let Some(x) = e { x } else { return None }` → `e?`
        if let (Expr::Let(l), Some((_, els))) = (&*i.cond, &i.else_branch)
            && let Pat::TupleStruct(ts) = &*l.pat
            && ts.path.is_ident("Some")
            && let [Pat::Ident(x)] = ts.elems.iter().collect::<Vec<_>>().as_slice()
            && x.by_ref.is_none()
            && x.subpat.is_none()
            && single_expr(&i.then_branch).is_some_and(|e| is_ident(e, &x.ident.to_string()))
            && returned(els).is_some_and(|r| is_ident(r, "None"))
            && !self.in_const
        {
            self.question_mark(i.if_token.span, i, &l.expr, false);
            return;
        }
        // An `else if` can't become `else c.then(…)`: remember it and skip its `bool-then`.
        if let Some((_, els)) = &i.else_branch
            && let Expr::If(inner) = &**els
        {
            let s = inner.span().start();
            self.handled.insert((s.line, s.column));
        }
        let s = i.span().start();
        let is_else_if = self.handled.contains(&(s.line, s.column));
        match (&*i.cond, &i.else_branch) {
            // `if let Some(_) = x` → `x.is_some()`
            (Expr::Let(l), _) => {
                let method = match &*l.pat {
                    Pat::TupleStruct(ts)
                        if ts.elems.len() == 1 && matches!(ts.elems[0], Pat::Wild(_)) =>
                    {
                        match ts.path.get_ident().map(|i| i.to_string()).as_deref() {
                            Some("Some") => Some("is_some"),
                            Some("Ok") => Some("is_ok"),
                            Some("Err") => Some("is_err"),
                            _ => None,
                        }
                    }
                    Pat::Path(p) if p.path.is_ident("None") => Some("is_none"),
                    Pat::Ident(p) if p.ident == "None" && p.subpat.is_none() => Some("is_none"),
                    _ => None,
                };
                if let Some(method) = method {
                    let new = format!("{}.{method}()", self.paren_if_loose(&l.expr));
                    self.pattern(
                        "redundant-pattern",
                        l.let_token.span,
                        Some(vec![self.replace(l, new)]),
                    );
                }
            }
            // `if c { Some(x) } else { None }` → `c.then(|| x)`
            (cond, Some((_, els))) if !is_else_if => {
                if let Some(Expr::Call(some)) = single_expr(&i.then_branch)
                    && is_ident(&some.func, "Some")
                    && some.args.len() == 1
                    && matches!(body_expr(els), Expr::Path(p) if p.path.is_ident("None"))
                    && !escapes(&some.args[0])
                {
                    let new = format!(
                        "{}.then(|| {})",
                        self.paren_if_loose(cond),
                        self.src_of(&some.args[0])
                    );
                    self.pattern("bool-then", i.if_token.span, Some(vec![self.replace(i, new)]));
                }
            }
            _ => {}
        }
    }

    pub fn legacy_match(&mut self, m: &syn::ExprMatch) {
        // `Ok(v) => v, Err(e) => match e {}` → `.into_ok()`, and the mirror → `.into_err()` (1.101).
        // The empty arm often carries `#[allow(unused)]`; it goes with the arm.
        if let [a, b] = m.arms.as_slice() {
            for (keep, never, ctor, method) in [(a, b, "Ok", "into_ok"), (b, a, "Ok", "into_ok"), (a, b, "Err", "into_err"), (b, a, "Err", "into_err")] {
                let other = if ctor == "Ok" { "Err" } else { "Ok" };
                if is_ctor(&keep.pat, ctor) && is_never_arm(never, other) {
                    let unit = matches!(&keep.pat, Pat::TupleStruct(ts) if matches!(&ts.elems[0], Pat::Tuple(t) if t.elems.is_empty()))
                        && matches!(body_expr(&keep.body), Expr::Tuple(t) if t.elems.is_empty());
                    let edits = (unit || yields_ctor_binding(keep, ctor))
                        .then(|| vec![self.replace(m, format!("{}.{method}()", self.paren_if_loose(&m.expr)))]);
                    self.pattern("into-ok", m.match_token.span, edits);
                    return;
                }
            }
        }
        if m.arms.len() != 2 || m.arms.iter().any(|a| !a.attrs.is_empty()) {
            return;
        }
        // `Some(x) => x, None => return None` / `Ok(x) => x, Err(e) => return Err(e)` → `e?`
        let [a, b] = [&m.arms[0], &m.arms[1]];
        let tried = [(a, b), (b, a)].into_iter().find_map(|(keep, bail)| {
            let ctor = bails_like_try(bail)?;
            yields_ctor_binding(keep, ctor).then_some(ctor)
        });
        // `?` isn't allowed in a `const fn`.
        if let Some(ctor) = tried.filter(|_| !self.in_const) {
            // In a closure, `?` on a `Result` leaves its error type for inference.
            let infer = ctor == "Ok" && self.closures > 0;
            self.question_mark(m.match_token.span, m, &m.expr, infer);
            return;
        }
        if matches!(&*m.expr, Expr::Reference(_)) {
            return; // `match &opt` binds by reference; `.map` would not
        }
        let (some, none) = if is_ctor(&m.arms[0].pat, "Some") && is_none_pat(&m.arms[1].pat) {
            (&m.arms[0], &m.arms[1])
        } else if is_none_pat(&m.arms[0].pat) && is_ctor(&m.arms[1].pat, "Some") {
            (&m.arms[1], &m.arms[0])
        } else {
            return;
        };
        let Pat::TupleStruct(ts) = &some.pat else { return };
        let bound = &ts.elems[0];
        let scrut = self.paren_if_loose(&m.expr);
        let some_body = body_expr(&some.body);
        let none_body = body_expr(&none.body);
        // Some(x) => Some(f(x)), None => None
        if let Expr::Call(c) = some_body
            && is_ident(&c.func, "Some")
            && c.args.len() == 1
            && is_ident(none_body, "None")
            && !escapes(&c.args[0])
        {
            let new = format!("{scrut}.map(|{}| {})", self.src_of(bound), self.src_of(&c.args[0]));
            self.pattern("option-map-match", m.match_token.span, Some(vec![self.replace(m, new)]));
            return;
        }
        // Some(x) => x, None => <value>
        if let Pat::Ident(p) = bound
            && p.subpat.is_none()
            && p.by_ref.is_none()
            && is_ident(some_body, &p.ident.to_string())
        {
            let new = if is_default_call(none_body) {
                Some(format!("{scrut}.unwrap_or_default()"))
            } else if matches!(none_body, Expr::Lit(_) | Expr::Path(_)) {
                Some(format!("{scrut}.unwrap_or({})", self.src_of(none_body)))
            } else if !is_diverging(none_body) && !escapes(none_body) {
                Some(format!("{scrut}.unwrap_or_else(|| {})", self.src_of(none_body)))
            } else {
                None // `None => return …` is `let … else`, not `unwrap_or`
            };
            if let Some(new) = new {
                self.pattern(
                    "match-unwrap-or",
                    m.match_token.span,
                    Some(vec![self.replace(m, new)]),
                );
            }
        }
    }

    /// `loop { match it.next() { Some(x) => …, None => break } }` → `while let`.
    pub fn legacy_loop(&mut self, l: &syn::ExprLoop) {
        if l.label.is_some() {
            return;
        }
        let [Stmt::Expr(Expr::Match(m), _)] = l.body.stmts.as_slice() else {
            return;
        };
        if m.arms.len() != 2 {
            return;
        }
        let is_break = |e: &Expr| matches!(body_expr(e), Expr::Break(b) if b.label.is_none() && b.expr.is_none());
        let (arm, wrapper) = match (&m.arms[0], &m.arms[1]) {
            (a, b) if is_break(&b.body) && is_none_pat(&b.pat) => (a, "Some"),
            (a, b) if is_break(&b.body) && is_err_wild(&b.pat) => (a, "Ok"),
            _ => return,
        };
        if !is_ctor(&arm.pat, wrapper) {
            return;
        }
        let Pat::TupleStruct(ts) = &arm.pat else { return };
        let body = match &*arm.body {
            Expr::Block(b) if b.label.is_none() => self.src_of(b).to_owned(),
            other => format!("{{ {}; }}", self.src_of(other)),
        };
        let new = format!(
            "while let {wrapper}({}) = {} {body}",
            self.src_of(&ts.elems[0]),
            self.src_of(&*m.expr)
        );
        self.pattern("while-let-loop", l.loop_token.span, Some(vec![self.replace(l, new)]));
    }

    /// `if s.starts_with(p) { … &s[p.len()..] … }` → `if let Some(rest) = s.strip_prefix(p)` (1.45);
    /// `ends_with` with `&s[..s.len() - p.len()]` → `strip_suffix`.
    /// Report `whole` as `scrutinee?`. No fix for a borrowed scrutinee (`&Option` isn't `Try`),
    /// a `match` with comments in it, or when `?` could leave a type to inference.
    fn question_mark(&mut self, at: proc_macro2::Span, whole: &impl Spanned, scrutinee: &Expr, infer: bool) {
        let text = self.src_of(whole);
        let fixable = !infer
            && !matches!(strip_parens(scrutinee), Expr::Reference(_))
            && !text.contains("//")
            && !text.contains("/*");
        let edits = fixable.then(|| vec![self.replace(whole, format!("{}?", self.paren_if_loose(scrutinee)))]);
        self.pattern("question-mark", at, edits);
    }

    fn manual_strip(&mut self, i: &syn::ExprIf) {
        let Expr::MethodCall(cond) = strip_parens(&i.cond) else { return };
        let prefix = match cond.method.to_string().as_str() {
            "starts_with" => true,
            "ends_with" => false,
            _ => return,
        };
        let recv = strip_parens(&cond.receiver);
        if cond.args.len() != 1 || !matches!(recv, Expr::Path(_) | Expr::Field(_)) {
            return;
        }
        let pat = &cond.args[0];
        // The pattern's length: `p.len()`, or the literal's byte length.
        let len_of = |e: &Expr| {
            let lit_len = match strip_parens(pat) {
                Expr::Lit(l) => match &l.lit {
                    Lit::Str(s) => Some(s.value().len()),
                    Lit::ByteStr(s) => Some(s.value().len()),
                    Lit::Char(c) => Some(c.value().len_utf8()),
                    Lit::Byte(_) => Some(1),
                    _ => None,
                },
                _ => None,
            };
            tokens(e) == format!("{} . len ()", tokens(pat))
                || lit_len.is_some_and(|n| matches!(strip_parens(e), Expr::Lit(l)
                    if matches!(&l.lit, Lit::Int(i) if i.base10_parse::<usize>().ok() == Some(n))))
        };
        struct Slices<'e> {
            recv: String,
            found: Vec<&'e syn::ExprRange>,
        }
        impl<'e> Visit<'e> for Slices<'e> {
            fn visit_expr_index(&mut self, x: &'e syn::ExprIndex) {
                if tokens(strip_parens(&x.expr)) == self.recv
                    && let Expr::Range(r) = &*x.index
                {
                    self.found.push(r);
                }
                syn::visit::visit_expr_index(self, x);
            }
        }
        let mut slices = Slices { recv: tokens(recv), found: Vec::new() };
        slices.visit_block(&i.then_branch);
        let recv_len = format!("{} . len ()", tokens(recv));
        let strips = slices.found.iter().any(|r| match (&r.start, &r.end, prefix) {
            (Some(start), None, true) => len_of(start),
            (None, Some(end), false) => matches!(strip_parens(end), Expr::Binary(b)
                if matches!(b.op, BinOp::Sub(_)) && tokens(&*b.left) == recv_len && len_of(&b.right)),
            _ => false,
        });
        if strips {
            self.pattern("manual-strip", cond.method.span(), None);
        }
    }

    /// `for x in s.iter_mut() { *x = 0; }` → `s.fill(0);` (1.50), for a literal, `None` or constant.
    pub fn legacy_for(&mut self, f: &syn::ExprForLoop) {
        let Pat::Ident(var) = &*f.pat else { return };
        let slice = match strip_parens(&f.expr) {
            Expr::MethodCall(m) if m.method == "iter_mut" && m.args.is_empty() => &*m.receiver,
            Expr::Reference(r) if r.mutability.is_some() => &*r.expr,
            _ => return,
        };
        let [Stmt::Expr(Expr::Assign(a), Some(_))] = f.body.stmts.as_slice() else { return };
        let target = matches!(&*a.left, Expr::Unary(u) if matches!(u.op, syn::UnOp::Deref(_))
            && matches!(&*u.expr, Expr::Path(p) if p.path.is_ident(&var.ident)));
        let value = strip_parens(&a.right);
        let constant = match value {
            Expr::Lit(_) => true,
            Expr::Unary(u) => matches!(u.op, syn::UnOp::Neg(_)) && matches!(&*u.expr, Expr::Lit(_)),
            e => is_ident(e, "None") || is_const_like(e),
        };
        if !target || !constant || f.label.is_some() {
            return;
        }
        // `&mut *v`: method calls auto-deref, so `v.fill(..)`.
        let mut slice = slice;
        while let Expr::Unary(u) = strip_parens(slice)
            && matches!(u.op, syn::UnOp::Deref(_))
        {
            slice = &u.expr;
        }
        // The loop is replaced whole: keep a commented one for a hand edit.
        let src = self.src_of(f);
        let edits = (!src.contains("//") && !src.contains("/*")).then(|| {
            let new = format!("{}.fill({});", self.paren_if_loose(slice), self.src_of(value));
            vec![self.replace(f, new)]
        });
        self.pattern("slice-fill", f.for_token.span, edits);
    }

    // ------------------------------------------------------------ blocks

    /// `let mut s = String::new(); r.read_to_string(&mut s)?;` → `std::io::read_to_string(r)?` (1.65).
    /// Rewritten only when `s` is then the block's value (`s` or `Ok(s)`).
    pub fn legacy_block(&mut self, b: &syn::Block) {
        self.fs_write(b);
        self.fs_read_split(b);
        for (i, pair) in b.stmts.windows(2).enumerate() {
            let [Stmt::Local(l), Stmt::Expr(read, Some(_))] = pair else { continue };
            let Some((var, buf)) = new_buffer(l) else { continue };
            // `r.read_to_string(&mut s)`, then `?`, `.unwrap()` or `.expect(..)`; never `.await`.
            let (call, after) = self.peel_handling(read);
            let Expr::MethodCall(call) = call else { continue };
            let into_var = matches!(call.args.first(), Some(Expr::Reference(r))
                if r.mutability.is_some() && matches!(&*r.expr, Expr::Path(p) if p.path.is_ident(var)));
            let s = call.method.span().start();
            if read_fn(&call.method.to_string(), buf).is_none()
                || call.args.len() != 1
                || !into_var
                || self.handled.contains(&(s.line, s.column))
            {
                continue;
            }
            // `File::open(p)?.read_to_string(&mut s)?` is `fs::read_to_string(p)?` (1.26).
            let (opened, open_after) = self.peel_handling(&call.receiver);
            if let Some(path) = self.file_call(opened, "open") {
                let fs_fn = read_fn(&call.method.to_string(), buf).unwrap();
                let value = format!("std::fs::{fs_fn}({}){after}", self.src_of(path));
                let edits = (open_after == after).then(|| self.read_into(b, i + 2, var, l.span().start(), value)).flatten();
                self.pattern("fs-read-write", call.method.span(), edits);
                continue;
            }
            if buf != "String" {
                continue;
            }
            let reader = match strip_parens(&call.receiver) {
                // a place: borrow it (`&mut R: Read`), so it isn't moved out of
                e @ Expr::Field(_) => format!("&mut {}", self.src_of(e)),
                e => self.src_of(e).to_owned(),
            };
            let value = format!("std::io::read_to_string({reader}){after}");
            let edits = self.returned_from(b, i + 2, var, l.span().start(), value);
            self.pattern("io-read-to-string", call.method.span(), edits);
        }
    }

    /// The tail form: `b.stmts[at]` is the block's value, `var` or `Ok(var)`, and the last
    /// statement. Then everything from `from` to it becomes `value` (or `Ok(value)`).
    fn returned_from(&self, b: &syn::Block, at: usize, var: &syn::Ident, from: LineColumn, value: String) -> Option<Vec<Edit>> {
        let Some(Stmt::Expr(tail, None)) = b.stmts.get(at) else { return None };
        if b.stmts.len() != at + 1 {
            return None;
        }
        let new = if *var == tokens(tail) {
            value
        } else if tokens(tail) == format!("Ok ({var})") {
            format!("Ok({value})")
        } else {
            return None;
        };
        Some(vec![self.edit(from, tail.span().end(), new)])
    }

    /// Like `returned_from`, and when the buffer is used further on, `let s = value;` in place of
    /// the statements before `b.stmts[at]`, keeping `mut` if `s` is changed after.
    fn read_into(&self, b: &syn::Block, at: usize, var: &syn::Ident, from: LineColumn, value: String) -> Option<Vec<Edit>> {
        if let Some(edits) = self.returned_from(b, at, var, from, value.clone()) {
            return Some(edits);
        }
        let rest: Vec<&str> = b.stmts[at..].iter().map(|s| self.src_of(s)).collect();
        let mutable = if rest.iter().any(|s| mutates(s, &var.to_string())) { "mut " } else { "" };
        Some(vec![self.edit(from, b.stmts[at - 1].span().end(), format!("let {mutable}{var} = {value};"))])
    }

    /// `e?`, `e.unwrap()` or `e.expect(..)` → (`e`, the suffix as written).
    fn peel_handling<'e>(&self, e: &'e Expr) -> (&'e Expr, String) {
        match e {
            Expr::Try(t) => (&*t.expr, "?".to_owned()),
            Expr::MethodCall(m) if matches!(m.method.to_string().as_str(), "unwrap" | "expect") => {
                (&*m.receiver, self.text[self.off(m.receiver.span().end())..self.off(m.span().end())].to_owned())
            }
            e => (e, String::new()),
        }
    }

    /// `File::open(p)` (for `f = "open"`) → `p`.
    fn file_call<'e>(&self, e: &'e Expr, f: &str) -> Option<&'e Expr> {
        let Expr::Call(c) = e else { return None };
        let path = self.resolve_expr_path(&c.func)?;
        (c.args.len() == 1 && path.len() == 4 && path[0] == "std" && path[1] == "fs" && path[2] == "File" && path[3] == f)
            .then(|| &c.args[0])
    }

    /// `let f = File::open(p)?;` → (`f`, `p`, the error handling).
    fn opened<'e>(&self, l: &'e syn::Local) -> Option<(&'e syn::Ident, &'e Expr, String)> {
        let Pat::Ident(f) = &l.pat else { return None };
        let init = l.init.as_ref().filter(|i| i.diverge.is_none())?;
        let (call, after) = self.peel_handling(&init.expr);
        Some((&f.ident, self.file_call(call, "open")?, after))
    }

    /// `File::create(p)?.write_all(b)?;` → `std::fs::write(p, b)?;` (1.26)
    fn fs_write(&mut self, b: &syn::Block) {
        for stmt in &b.stmts {
            let Stmt::Expr(e, Some(_)) = stmt else { continue };
            let (call, after) = self.peel_handling(e);
            let Expr::MethodCall(call) = call else { continue };
            if call.method != "write_all" || call.args.len() != 1 {
                continue;
            }
            let (created, create_after) = self.peel_handling(&call.receiver);
            let Some(path) = self.file_call(created, "create") else { continue };
            let edits = (create_after == after).then(|| {
                let new = format!("std::fs::write({}, {}){after}", self.src_of(path), self.src_of(&call.args[0]));
                vec![self.replace(e, new)]
            });
            self.pattern("fs-read-write", call.method.span(), edits);
        }
    }

    /// `let mut f = File::open(p)?; let mut s = String::new(); f.read_to_string(&mut s)?;`
    /// (the two `let`s in either order) → `fs::read_to_string(p)?`, when `f` isn't used after.
    fn fs_read_split(&mut self, b: &syn::Block) {
        for (i, w) in b.stmts.windows(3).enumerate() {
            let [Stmt::Local(x), Stmt::Local(y), Stmt::Expr(read, Some(_))] = w else { continue };
            let ((file, path, open_after), (var, buf)) = match (self.opened(x), new_buffer(y), self.opened(y), new_buffer(x)) {
                (Some(o), Some(n), _, _) | (_, _, Some(o), Some(n)) => (o, n),
                _ => continue,
            };
            let (call, after) = self.peel_handling(read);
            let Expr::MethodCall(call) = call else { continue };
            let into_var = matches!(call.args.first(), Some(Expr::Reference(r))
                if r.mutability.is_some() && matches!(&*r.expr, Expr::Path(p) if p.path.is_ident(var)));
            let Some(fs_fn) = read_fn(&call.method.to_string(), buf) else { continue };
            if call.args.len() != 1 || !into_var || !is_ident(&call.receiver, &file.to_string()) {
                continue;
            }
            let file = file.to_string();
            if b.stmts[i + 3..].iter().any(|s| mentions(self.src_of(s), &file)) {
                continue; // the file is used again
            }
            let s = call.method.span().start();
            self.handled.insert((s.line, s.column));
            let value = format!("std::fs::{fs_fn}({}){after}", self.src_of(path));
            let edits = (open_after == after).then(|| self.read_into(b, i + 3, var, x.span().start(), value)).flatten();
            self.pattern("fs-read-write", call.method.span(), edits);
        }
    }

    // ------------------------------------------------------------ items

    pub fn legacy_fn(&mut self, block: &syn::Block) {
        let Some(Stmt::Expr(Expr::Return(r), semi)) = block.stmts.last() else {
            return;
        };
        let Some(value) = &r.expr else { return };
        let stmt_end = match semi {
            Some(s) => s.span().end(),
            None => r.span().end(),
        };
        let edits = vec![self.edit(r.span().start(), stmt_end, self.src_of(&**value))];
        self.pattern("needless-return", r.return_token.span, Some(edits));
    }

    pub fn legacy_struct_expr(&mut self, s: &syn::ExprStruct) {
        for f in &s.fields {
            if let (Some(_), Member::Named(id), Expr::Path(p)) = (&f.colon_token, &f.member, &f.expr)
                && p.path.is_ident(id)
                && f.attrs.is_empty()
            {
                let edits = vec![self.edit(id.span().end(), f.expr.span().end(), "")];
                self.pattern("field-shorthand", f.span(), Some(edits));
            }
        }
    }

    pub fn legacy_struct_pat(&mut self, s: &syn::PatStruct) {
        for f in &s.fields {
            if let (Some(_), Member::Named(id), Pat::Ident(p)) = (&f.colon_token, &f.member, &*f.pat)
                && p.ident == *id
                && p.by_ref.is_none()
                && p.mutability.is_none()
                && p.subpat.is_none()
                && f.attrs.is_empty()
            {
                let edits = vec![self.edit(id.span().end(), f.pat.span().end(), "")];
                self.pattern("field-shorthand", f.span(), Some(edits));
            }
        }
    }

    /// `const X: &'static str` → `&str` (1.17). Only plain consts and statics:
    /// associated consts keep their lifetimes.
    pub fn legacy_static_ty(&mut self, ty: &Type) {
        let mut spans = Vec::new();
        collect_static_refs(ty, &mut spans);
        for (lt_start, lt_end) in spans {
            let (a, mut b) = (self.off(lt_start), self.off(lt_end));
            b += self.text[b..].len() - self.text[b..].trim_start().len();
            let edit = self.edit_offsets(a, b, "");
            self.pattern_at("static-lifetime", lt_start, lt_end, Some(vec![edit]));
        }
    }

    /// `Box<Trait + Send>` → `Box<dyn Trait + Send>`. A lone `Box<Trait>` is
    /// indistinguishable from a type without types, and syn 3 rejects bare `Fn(…)`
    /// types outright, so only the `+` form is seen.
    pub fn legacy_type(&mut self, ty: &Type) {
        if let Type::TraitObject(t) = ty
            && t.dyn_token.is_none()
        {
            let at = ty.span().start();
            let edits = vec![self.edit(at, at, "dyn ")];
            self.pattern("bare-trait-object", ty.span(), Some(edits));
        }
    }

    /// `fn description` and `fn cause` written inside `impl std::error::Error for T`.
    /// Both are deprecated: `description` (1.42) is replaced by `Display`, `cause` (1.33) by `source`.
    pub fn legacy_error_impl(&mut self, i: &syn::ItemImpl) {
        let Some((trait_path, _)) = &i.trait_ else {
            return;
        };
        // Only the std trait: other traits are also named `Error` (serde's, for one).
        let path = Expr::Path(syn::ExprPath { attrs: Vec::new(), qself: None, path: trait_path.clone() });
        let is_std_error = self.resolve_expr_path(&path).is_some_and(|p| {
            matches!(p.iter().map(String::as_str).collect::<Vec<_>>().as_slice(), ["std" | "core", "error", "Error"])
        });
        if !is_std_error {
            return;
        }
        // `#[cfg(feature = "std")] impl std::error::Error` → an ungated `impl core::error::Error` (1.81)
        if let Some(cfg) = i.attrs.iter().find(|a| {
            a.path().is_ident("cfg")
                && a.meta.require_list().is_ok_and(|l| tokens(&l.tokens).replace(' ', "") == "feature=\"std\"")
        }) {
            self.pattern("cfg-std-error-impl", cfg.span(), None);
        }
        for item in &i.items {
            let syn::ImplItem::Fn(f) = item else { continue };
            match f.sig.ident.to_string().as_str() {
                // Callers get a default message instead of ours, so this is a dangerous fix.
                "description" => {
                    let edits = vec![self.delete_lines(f.span().start(), f.span().end())];
                    self.pattern("error-description-impl", f.sig.ident.span(), Some(edits));
                }
                // `source` returns `Option<&(dyn Error + 'static)>`: the signature changes too.
                "cause" => self.pattern("error-cause-impl", f.sig.ident.span(), None),
                _ => {}
            }
        }
    }

    /// `impl<'a> Foo<'a>` → `impl Foo<'_>` when `'a` is named nowhere else (1.31).
    pub fn legacy_impl(&mut self, i: &syn::ItemImpl) {
        use syn::GenericParam;
        if i.generics.params.is_empty() || i.generics.where_clause.is_some() {
            return;
        }
        let mut names = Vec::new();
        for p in &i.generics.params {
            match p {
                GenericParam::Lifetime(l) if l.bounds.is_empty() => {
                    names.push(l.lifetime.ident.to_string())
                }
                _ => return,
            }
        }
        struct Lts(Vec<(String, LineColumn, LineColumn)>);
        impl<'ast> Visit<'ast> for Lts {
            fn visit_lifetime(&mut self, l: &'ast syn::Lifetime) {
                self.0.push((l.ident.to_string(), l.span().start(), l.span().end()));
            }
        }
        let mut all = Lts(Vec::new());
        all.visit_item_impl(i);
        let mut edits = Vec::new();
        let (self_start, self_end) = (i.self_ty.span().start(), i.self_ty.span().end());
        let within = |p: LineColumn| (p.line, p.column) >= (self_start.line, self_start.column)
            && (p.line, p.column) < (self_end.line, self_end.column);
        for name in &names {
            let uses: Vec<_> = all.0.iter().filter(|(n, _, _)| n == name).collect();
            // the declaration plus exactly one use, inside the self type
            let [_, (_, a, b)] = uses.as_slice() else { return };
            if !within(*a) {
                return;
            }
            edits.push(self.edit(*a, *b, "'_"));
        }
        edits.push(self.edit(
            i.generics.lt_token.map_or(i.impl_token.span.end(), |t| t.span().start()),
            i.generics.gt_token.map_or(i.impl_token.span.end(), |t| t.span().end()),
            "",
        ));
        self.pattern("impl-lifetime-elision", i.impl_token.span, Some(edits));
    }
}

fn is_none_pat(p: &Pat) -> bool {
    match p {
        Pat::Path(p) => p.path.is_ident("None"),
        Pat::Ident(p) => p.ident == "None" && p.subpat.is_none(),
        _ => false,
    }
}

/// `return v`, bare or as a block's only statement → `v`.
fn returned(e: &Expr) -> Option<&Expr> {
    let e = match strip_parens(e) {
        Expr::Block(b) => match b.block.stmts.as_slice() {
            [Stmt::Expr(e, _)] => e,
            _ => return None,
        },
        e => e,
    };
    match e {
        Expr::Return(r) => r.expr.as_deref(),
        _ => None,
    }
}

/// `None => return None` (→ `"Some"`), or `Err(e) => return Err(e)`, `Err(e.into())` or
/// `Err(From::from(e))` (→ `"Ok"`): the arm `?` would take.
fn bails_like_try(arm: &syn::Arm) -> Option<&'static str> {
    let ret = strip_parens(returned(&arm.body)?);
    if is_none_pat(&arm.pat) {
        return is_ident(ret, "None").then_some("Some");
    }
    let Pat::TupleStruct(ts) = &arm.pat else { return None };
    let [Pat::Ident(e)] = ts.elems.iter().collect::<Vec<_>>()[..] else { return None };
    let Expr::Call(c) = ret else { return None };
    if !ts.path.is_ident("Err") || e.by_ref.is_some() || e.subpat.is_some() || !is_ident(&c.func, "Err") || c.args.len() != 1 {
        return None;
    }
    let e = e.ident.to_string();
    let ok = match strip_parens(&c.args[0]) {
        Expr::MethodCall(m) => m.method == "into" && m.args.is_empty() && is_ident(&m.receiver, &e),
        Expr::Call(f) => {
            path_idents(&f.func).is_some_and(|p| p.ends_with(&["From".to_owned(), "from".to_owned()]))
                && f.args.len() == 1
                && is_ident(&f.args[0], &e)
        }
        arg => is_ident(arg, &e),
    };
    ok.then_some("Ok")
}

/// `Some(x) => x` (for `ctor = "Some"`) or `Ok(x) => x`.
fn yields_ctor_binding(arm: &syn::Arm, ctor: &str) -> bool {
    let Pat::TupleStruct(ts) = &arm.pat else { return false };
    let [Pat::Ident(x)] = ts.elems.iter().collect::<Vec<_>>()[..] else { return false };
    ts.path.is_ident(ctor) && x.by_ref.is_none() && x.subpat.is_none() && is_ident(body_expr(&arm.body), &x.ident.to_string())
}

/// `m.into_iter().map(|(k, _)| k)` → (the `into_iter` call, `"into_keys"`), or `into_values`.
fn into_keys_call(m: &syn::ExprMethodCall) -> Option<(&syn::ExprMethodCall, &'static str)> {
    let Expr::MethodCall(r) = &*m.receiver else { return None };
    let Expr::Closure(c) = &m.args[0] else { return None };
    let ([Pat::Tuple(t)], true) = (&c.inputs.iter().collect::<Vec<_>>()[..], r.method == "into_iter" && r.args.is_empty()) else {
        return None;
    };
    let [first, second] = &t.elems.iter().collect::<Vec<_>>()[..] else { return None };
    let ignored = |p: &Pat| match p {
        Pat::Wild(_) => true,
        Pat::Ident(i) => i.ident.to_string().starts_with('_') && i.subpat.is_none(),
        _ => false,
    };
    let yields = |p: &Pat| matches!(p, Pat::Ident(i) if i.by_ref.is_none() && i.subpat.is_none() && is_ident(body_expr(&c.body), &i.ident.to_string()));
    if yields(first) && ignored(second) {
        Some((r, "into_keys"))
    } else if ignored(first) && yields(second) {
        Some((r, "into_values"))
    } else {
        None
    }
}

/// `match e {}` on the variable `e`.
fn is_empty_match(e: &Expr, var: &str) -> bool {
    matches!(e, Expr::Match(m) if m.arms.is_empty() && is_ident(&m.expr, var))
}

/// `Err(e) => match e {}` (for `ctor = "Err"`): an arm that can't be reached.
fn is_never_arm(arm: &syn::Arm, ctor: &str) -> bool {
    let Pat::TupleStruct(ts) = &arm.pat else { return false };
    let [Pat::Ident(e)] = ts.elems.iter().collect::<Vec<_>>()[..] else { return false };
    ts.path.is_ident(ctor) && is_empty_match(body_expr(&arm.body), &e.ident.to_string())
}

/// `2`, `2.0`, `2f64`, `2.0_f32`.
fn is_two(e: &Expr) -> bool {
    match e {
        Expr::Lit(syn::ExprLit { lit: Lit::Float(f), .. }) => f.base10_parse::<f64>().ok() == Some(2.0),
        Expr::Lit(syn::ExprLit { lit: Lit::Int(i), .. }) => i.base10_parse::<u64>().ok() == Some(2),
        _ => false,
    }
}

fn is_float_lit(e: &Expr) -> bool {
    matches!(e, Expr::Lit(syn::ExprLit { lit: Lit::Float(_), .. }))
}

/// The `a` of a ceiling division's numerator: `a + b - 1` or `a + (b - 1)` over `b`, or
/// `a + 7` over `8`.
fn ceil_numerator<'e>(num: &'e Expr, den: &Expr) -> Option<&'e Expr> {
    let Expr::Binary(top) = num else { return None };
    let den_t = tokens(den);
    match top.op {
        // (a + b) - 1
        BinOp::Sub(_) if is_int(&top.right, 1) => {
            let Expr::Binary(add) = &*top.left else { return None };
            if !matches!(add.op, BinOp::Add(_)) {
                return None;
            }
            if tokens(&add.right) == den_t {
                Some(&add.left)
            } else if tokens(&add.left) == den_t {
                Some(&add.right)
            } else {
                None
            }
        }
        BinOp::Add(_) => {
            // a + (b - 1)
            if let Expr::Paren(p) = &*top.right
                && let Expr::Binary(sub) = &*p.expr
                && matches!(sub.op, BinOp::Sub(_))
                && is_int(&sub.right, 1)
                && tokens(&sub.left) == den_t
            {
                return Some(&top.left);
            }
            // a + 7 over 8
            let n = int_value(den)?;
            (n > 1 && int_value(&top.right) == Some(n - 1) && !matches!(&*top.left, Expr::Lit(_))).then_some(&*top.left)
        }
        _ => None,
    }
}

/// `let mut s = String::new();` / `Vec::new()` → (`s`, `"String"` / `"Vec"`).
fn new_buffer(l: &syn::Local) -> Option<(&syn::Ident, &'static str)> {
    let Pat::Ident(var) = &l.pat else { return None };
    let init = l.init.as_ref().filter(|i| i.diverge.is_none())?;
    let Expr::Call(c) = &*init.expr else { return None };
    let Expr::Path(p) = &*c.func else { return None };
    let buf = match tokens(&p.path).as_str() {
        "String :: new" => "String",
        "Vec :: new" => "Vec",
        _ => return None,
    };
    (var.mutability.is_some() && var.subpat.is_none() && c.args.is_empty()).then_some((&var.ident, buf))
}

/// Does `text` change `var`: `&mut var`, `var = …`, `var += …`, or a mutating method?
fn mutates(text: &str, var: &str) -> bool {
    const METHODS: &[&str] = &[
        "push", "push_str", "extend", "extend_from_slice", "clear", "truncate", "insert", "insert_str", "retain",
        "drain", "sort", "sort_by", "sort_by_key", "sort_unstable", "dedup", "reverse", "pop", "remove",
        "split_off", "resize", "append", "make_ascii_lowercase", "make_ascii_uppercase", "as_mut", "iter_mut",
        "as_mut_str", "as_mut_slice", "reserve", "shrink_to_fit",
    ];
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(var).any(|(i, _)| {
        let (before, after) = (&text[..i], &text[i + var.len()..]);
        if before.chars().next_back().is_some_and(ident) || after.chars().next().is_some_and(ident) {
            return false;
        }
        let after = after.trim_start();
        if before.trim_end().strip_suffix("mut").is_some_and(|b| b.trim_end().ends_with('&')) {
            return true;
        }
        if let Some(op) = after.strip_prefix('=') {
            return !op.starts_with('=');
        }
        if ["+=", "-=", "*=", "/=", "|=", "&=", "^=", "%=", "<<=", ">>="].iter().any(|op| after.starts_with(op)) {
            return true;
        }
        let Some(call) = after.strip_prefix('.') else { return false };
        let method: String = call.trim_start().chars().take_while(|c| ident(*c)).collect();
        METHODS.contains(&method.as_str())
    })
}

/// The `std::fs` function for reading a whole file into `buf` with `method`.
fn read_fn(method: &str, buf: &str) -> Option<&'static str> {
    match (method, buf) {
        ("read_to_string", "String") => Some("read_to_string"),
        ("read_to_end", "Vec") => Some("read"),
        _ => None,
    }
}

fn int_value(e: &Expr) -> Option<u64> {
    match e {
        Expr::Lit(syn::ExprLit { lit: Lit::Int(i), .. }) => i.base10_parse().ok(),
        _ => None,
    }
}

fn is_err_wild(p: &Pat) -> bool {
    matches!(p, Pat::TupleStruct(ts) if ts.path.is_ident("Err") && ts.elems.len() == 1 && matches!(ts.elems[0], Pat::Wild(_)))
}

/// Every `&'static` in `ty` that elision would infer on its own: references nested in
/// references, slices, arrays, tuples, and generic arguments. Function pointer and
/// trait-object types are skipped, where elision means something different.
fn collect_static_refs(ty: &Type, out: &mut Vec<(LineColumn, LineColumn)>) {
    match ty {
        Type::Reference(r) => {
            if let Some(lt) = &r.lifetime
                && lt.ident == "static"
            {
                out.push((lt.span().start(), lt.span().end()));
            }
            collect_static_refs(&r.elem, out);
        }
        Type::Slice(s) => collect_static_refs(&s.elem, out),
        Type::Array(a) => collect_static_refs(&a.elem, out),
        Type::Paren(p) => collect_static_refs(&p.elem, out),
        Type::Tuple(t) => t.elems.iter().for_each(|e| collect_static_refs(e, out)),
        Type::Path(p) => {
            for seg in &p.path.segments {
                if let syn::PathArguments::AngleBracketed(a) = &seg.arguments {
                    for arg in &a.args {
                        if let syn::GenericArgument::Type(t) = arg {
                            collect_static_refs(t, out);
                        }
                    }
                }
            }
        }
        _ => {}
    }
}

/// One side of a range check, read as `x OP value`.
struct Bound<'e> {
    x: String,
    x_expr: &'e Expr,
    value: &'e Expr,
    /// `x < value` / `x <= value`, rather than `x > value` / `x >= value`.
    below: bool,
    inclusive: bool,
}

/// `x >= lo`, `lo <= x`, `x < hi`, …: a place (a path or field) compared with a bound
/// that has no side effects (a literal or a constant).
fn bound_of(b: &syn::ExprBinary) -> Option<Bound<'_>> {
    let (below, inclusive) = match b.op {
        BinOp::Lt(_) => (true, false),
        BinOp::Le(_) => (true, true),
        BinOp::Gt(_) => (false, false),
        BinOp::Ge(_) => (false, true),
        _ => return None,
    };
    let (left, right) = (strip_parens(&b.left), strip_parens(&b.right));
    if is_place(left) && is_bound(right) {
        Some(Bound { x: tokens(left), x_expr: left, value: right, below, inclusive })
    } else if is_bound(left) && is_place(right) {
        Some(Bound { x: tokens(right), x_expr: right, value: left, below: !below, inclusive })
    } else {
        None
    }
}

/// A variable or field (not a constant).
fn is_place(e: &Expr) -> bool {
    matches!(e, Expr::Field(_)) || matches!(e, Expr::Path(_)) && !is_const_like(e)
}

/// A literal, a negative literal, or a constant (`MAX`, `u8::MAX`, `Self::LIMIT`).
fn is_bound(e: &Expr) -> bool {
    match e {
        Expr::Lit(_) => true,
        Expr::Unary(u) => matches!(u.op, syn::UnOp::Neg(_)) && matches!(&*u.expr, Expr::Lit(_)),
        e => is_const_like(e),
    }
}

/// An all-caps last path segment, i.e. a constant.
fn is_const_like(e: &Expr) -> bool {
    matches!(e, Expr::Path(p) if p.path.segments.last().is_some_and(|s| {
        let s = s.ident.to_string();
        s.chars().any(char::is_alphabetic) && !s.chars().any(char::is_lowercase)
    }))
}
