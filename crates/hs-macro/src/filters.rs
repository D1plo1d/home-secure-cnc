// SPDX-License-Identifier: AGPL-3.0-or-later

//! What can be done with a value: `value|filter`, `value is test` and `value.method()`.

use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use alloc::{format, vec};
use core::cmp::Ordering;

use crate::eval::{attr, item};
use crate::number::{self, Spec};
use crate::value::{MOST, Number, Result, Value, calculate, fail, find, put, undefined};

const FILTERS: [&str; 45] = [
    "abs",
    "attr",
    "batch",
    "capitalize",
    "center",
    "count",
    "d",
    "default",
    "dictsort",
    "e",
    "escape",
    "first",
    "float",
    "format",
    "indent",
    "int",
    "items",
    "join",
    "last",
    "length",
    "list",
    "lower",
    "map",
    "max",
    "min",
    "random",
    "reject",
    "rejectattr",
    "replace",
    "reverse",
    "round",
    "safe",
    "select",
    "selectattr",
    "slice",
    "sort",
    "string",
    "sum",
    "title",
    "tojson",
    "trim",
    "truncate",
    "unique",
    "upper",
    "wordcount",
];

const TESTS: [&str; 34] = [
    "boolean",
    "callable",
    "defined",
    "divisibleby",
    "eq",
    "equalto",
    "even",
    "false",
    "filter",
    "float",
    "ge",
    "greaterthan",
    "gt",
    "in",
    "integer",
    "iterable",
    "le",
    "lessthan",
    "lower",
    "lt",
    "mapping",
    "ne",
    "none",
    "number",
    "odd",
    "sameas",
    "sequence",
    "string",
    "test",
    "true",
    "undefined",
    "upper",
    // Only as words in quotes, for `select` and the like.
    "==",
    "!=",
];

pub(crate) fn is_filter(name: &str) -> bool {
    FILTERS.contains(&name)
}

pub(crate) fn is_test(name: &str) -> bool {
    TESTS.contains(&name) || sign_of(name).is_some()
}

/// What something is called with.
#[derive(Clone, Debug, Default)]
pub(crate) struct Given {
    pub(crate) all: Vec<Value>,
    pub(crate) named: Vec<(Rc<str>, Value)>,
}

impl Given {
    /// What was given at this place, or by this name.
    pub(crate) fn get(&self, at: usize, name: &str) -> Option<&Value> {
        let named = self.named.iter().find(|(n, _)| &**n == name);
        self.all.get(at).or(named.map(|(_, value)| value))
    }

    fn need(&self, at: usize, name: &str) -> Result<&Value> {
        match self.get(at, name) {
            Some(value) => Ok(value),
            None => fail(format!("missing argument '{name}'")),
        }
    }

    fn is(&self, at: usize, name: &str) -> bool {
        self.get(at, name).is_some_and(Value::is_true)
    }

    fn int(&self, at: usize, name: &str, otherwise: i64) -> Result<i64> {
        match self.get(at, name) {
            Some(value) => value.int(),
            None => Ok(otherwise),
        }
    }

    fn shown(&self, at: usize, name: &str, otherwise: &str) -> String {
        match self.get(at, name) {
            Some(value) => value.shown(),
            None => otherwise.into(),
        }
    }

    /// No more than so many, and none that nobody knows.
    fn check(&self, names: &[&str]) -> Result<()> {
        if self.all.len() > names.len() {
            return fail(format!("takes {} arguments at most", names.len()));
        }
        match self.named.iter().find(|(n, _)| !names.contains(&&**n)) {
            Some((name, _)) => fail(format!("unexpected argument '{name}'")),
            None => Ok(()),
        }
    }

    fn behind(&self, count: usize) -> Self {
        Self {
            all: self.all.iter().skip(count).cloned().collect(),
            named: self.named.clone(),
        }
    }
}

/// Follows `a.b.0` from a value.
fn follow(value: &Value, path: &Value) -> Result<Value> {
    let Some(path) = path.as_text() else {
        return item(value, path);
    };
    path.split('.')
        .try_fold(value.clone(), |value, part| match part.parse() {
            Ok(index) => item(&value, &Value::Int(index)),
            Err(_) => item(&value, &Value::text(part)),
        })
}

/// What to sort something by.
fn key(value: &Value, by: Option<&Value>, exact: bool) -> Result<Vec<Value>> {
    let one = |value: Value| match &value {
        Value::Text(text) if !exact => Value::text(text.to_lowercase()),
        _ => value,
    };
    match by {
        None | Some(Value::None) => Ok(vec![one(value.clone())]),
        Some(Value::Text(names)) => names
            .split(',')
            .map(|name| follow(value, &Value::text(name)).map(one))
            .collect(),
        Some(by) => Ok(vec![one(follow(value, by)?)]),
    }
}

fn order(a: &[Value], b: &[Value]) -> Result<Ordering> {
    for (a, b) in a.iter().zip(b) {
        if a.same(b) {
            continue;
        }
        let found = a.compare(b)?.unwrap_or(Ordering::Equal);
        if found != Ordering::Equal {
            return Ok(found);
        }
    }
    Ok(Ordering::Equal)
}

fn sorted(items: Vec<(Vec<Value>, Value)>, down: bool) -> Result<Vec<Value>> {
    let mut wrong = None;
    let mut items = items;
    items.sort_by(|(a, _), (b, _)| {
        let found = order(a, b).unwrap_or_else(|why| {
            wrong.get_or_insert(why);
            Ordering::Equal
        });
        if down { found.reverse() } else { found }
    });
    match wrong {
        Some(why) => Err(why),
        None => Ok(items.into_iter().map(|(_, value)| value).collect()),
    }
}

fn to_int(value: &Value, base: u32) -> Result<Option<i64>> {
    let cut = |value: f64| -> Result<Option<i64>> {
        if value.is_nan() {
            return Ok(None);
        }
        let cut = libm::trunc(value);
        match libm::fabs(cut) < 9.2e18 {
            true => Ok(Some(cut as i64)),
            false => fail("a number is too large"),
        }
    };
    match value {
        Value::Undefined(why) => undefined(why),
        Value::Text(text) => match number::read_int(text, base) {
            Some(value) => Ok(Some(value)),
            None => number::read_float(text).map_or(Ok(None), cut),
        },
        _ => match value.number() {
            Some(Number::Int(value)) => Ok(Some(value)),
            Some(Number::Float(value)) => cut(value),
            None => Ok(None),
        },
    }
}

fn to_float(value: &Value) -> Result<Option<f64>> {
    match value {
        Value::Undefined(why) => undefined(why),
        Value::Text(text) => Ok(number::read_float(text)),
        _ => Ok(value.number().map(Number::float)),
    }
}

fn capitalized(text: &str) -> String {
    let mut rest = text.chars();
    match rest.next() {
        Some(first) => first.to_uppercase().collect::<String>() + &rest.as_str().to_lowercase(),
        None => String::new(),
    }
}

fn centered(text: &str, width: usize, fill: char, side: Ordering) -> String {
    let short = width.min(MOST).saturating_sub(text.chars().count());
    let left = match side {
        Ordering::Less => 0,
        Ordering::Greater => short,
        // As Python has it: the odd one goes left if the width is odd too.
        Ordering::Equal => short / 2 + (short & width & 1),
    };
    let fill = |count: usize| core::iter::repeat_n(fill, count).collect::<String>();
    format!("{}{text}{}", fill(left), fill(short - left))
}

/// As JSON, for `tojson`.
fn json(value: &Value, out: &mut String, depth: usize) -> Result<()> {
    if depth > 8 {
        return fail("too much of this is inside something else");
    }
    match value {
        Value::None => out.push_str("null"),
        Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Value::Int(_) | Value::Float(_) => out.push_str(&value.repr()),
        Value::Text(text) => {
            out.push('"');
            for c in text.chars() {
                match c {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    '<' | '>' | '&' | '\'' | '\0'..='\x1f' | '\x7f'.. => {
                        let mut units = [0; 2];
                        for unit in c.encode_utf16(&mut units) {
                            out.push_str(&format!("\\u{unit:04x}"));
                        }
                    }
                    _ => out.push(c),
                }
            }
            out.push('"');
        }
        Value::List(_) | Value::Tuple(_) | Value::Place(_) => {
            out.push('[');
            for (i, item) in value.items()?.iter().enumerate() {
                out.push_str(if i > 0 { ", " } else { "" });
                json(item, out, depth + 1)?;
            }
            out.push(']');
        }
        Value::Dict(pairs) => {
            let pairs = pairs.borrow().clone();
            let all = pairs.into_iter().map(|(key, value)| {
                let pair = Value::Tuple(Rc::new(vec![key.clone(), value]));
                (vec![key], pair)
            });
            out.push('{');
            for (i, pair) in sorted(all.collect(), false)?.iter().enumerate() {
                out.push_str(if i > 0 { ", " } else { "" });
                let pair = pair.items()?;
                json(&Value::text(pair[0].shown()), out, depth + 1)?;
                out.push_str(": ");
                json(&pair[1], out, depth + 1)?;
            }
            out.push('}');
        }
        _ => return fail(format!("'{}' has no way to be JSON", value.kind())),
    }
    Ok(())
}

#[inline(never)]
pub(crate) fn filter(name: &str, value: &Value, given: &Given) -> Result<Value> {
    let text = || value.shown();
    let known = |names: &[&str]| given.check(names);
    Ok(match name {
        "abs" => match value.number() {
            Some(Number::Int(value)) => Value::Int(value.wrapping_abs()),
            Some(Number::Float(value)) => Value::Float(libm::fabs(value)),
            None => return bad("abs", value),
        },
        "attr" => attr(value, &given.shown(0, "name", "")),
        "batch" | "slice" => {
            known(&["count", "fill_with"])?;
            let count = given.need(0, "count")?.int()?.max(1) as usize;
            let items = value.items()?;
            let fill = given.get(1, "fill_with");
            let fill = fill.filter(|fill| !matches!(fill, Value::None));
            let mut out: Vec<Vec<Value>> = Vec::new();
            if name == "batch" {
                out.extend(items.chunks(count).map(<[Value]>::to_vec));
                if let (Some(fill), Some(last)) = (fill, out.last_mut()) {
                    last.resize(count.min(MOST), fill.clone());
                }
            } else {
                let (each, more) = (items.len() / count, items.len() % count);
                let mut rest = &items[..];
                for i in 0..count.min(MOST) {
                    let (now, after) = rest.split_at(each + usize::from(i < more));
                    let mut now = now.to_vec();
                    if let Some(fill) = fill.filter(|_| i >= more) {
                        now.push(fill.clone());
                    }
                    (rest, _) = (after, out.push(now));
                }
            }
            Value::list(out.into_iter().map(Value::list).collect())
        }
        "capitalize" => Value::text(capitalized(&text())),
        "center" => {
            known(&["width"])?;
            let width = given.int(0, "width", 80)?.max(0) as usize;
            Value::text(centered(&text(), width, ' ', Ordering::Equal))
        }
        "count" | "length" => match value.len() {
            Some(len) => Value::Int(len as i64),
            None => return fail(format!("object of type '{}' has no len()", value.kind())),
        },
        "d" | "default" => {
            known(&["default_value", "boolean"])?;
            let gone = matches!(value, Value::Undefined(_));
            match gone || given.is(1, "boolean") && !value.is_true() {
                true => given
                    .get(0, "default_value")
                    .cloned()
                    .unwrap_or(Value::text("")),
                false => value.clone(),
            }
        }
        "dictsort" => {
            known(&["case_sensitive", "by", "reverse"])?;
            let Value::Dict(pairs) = value else {
                return bad(name, value);
            };
            let by = usize::from(given.shown(1, "by", "key") == "value");
            let mut out = Vec::new();
            for (k, v) in pairs.borrow().iter() {
                let pair = [k.clone(), v.clone()];
                let by = key(&pair[by], None, given.is(0, "case_sensitive"))?;
                out.push((by, Value::Tuple(Rc::new(pair.into()))));
            }
            Value::list(sorted(out, given.is(2, "reverse"))?)
        }
        "e" | "escape" => {
            let signs = [
                ("&", "&amp;"),
                (">", "&gt;"),
                ("<", "&lt;"),
                ("'", "&#39;"),
                ("\"", "&#34;"),
            ];
            let all = signs.iter();
            Value::text(all.fold(text(), |text, (from, to)| text.replace(from, to)))
        }
        "first" => match value.items()?.into_iter().next() {
            Some(first) => first,
            None => Value::Undefined("No first item, sequence was empty.".into()),
        },
        "last" => match value.items()?.pop() {
            Some(last) => last,
            None => Value::Undefined("No last item, sequence was empty.".into()),
        },
        "random" => return fail("a printer does nothing at random"),
        "float" => {
            known(&["default"])?;
            match to_float(value)? {
                Some(value) => Value::Float(value),
                None => given
                    .get(0, "default")
                    .cloned()
                    .unwrap_or(Value::Float(0.0)),
            }
        }
        "int" => {
            known(&["default", "base"])?;
            let base = given.int(1, "base", 10)?.clamp(0, 99) as u32;
            match to_int(value, base)? {
                Some(value) => Value::Int(value),
                None => given.get(0, "default").cloned().unwrap_or(Value::Int(0)),
            }
        }
        "format" => {
            let what = match given.named.is_empty() {
                true => Value::Tuple(Rc::new(given.all.clone())),
                false => {
                    let named = given.named.iter();
                    Value::dict(named.map(|(n, v)| (Value::text(&**n), v.clone())).collect())
                }
            };
            Value::text(printf(&text(), &what)?)
        }
        "indent" => {
            known(&["width", "first", "blank"])?;
            if !matches!(value, Value::Text(_) | Value::Undefined(_)) {
                return bad(name, value);
            }
            let by = match given.get(0, "width") {
                Some(Value::Text(by)) => by.to_string(),
                _ => " ".repeat(given.int(0, "width", 4)?.clamp(0, 200) as usize),
            };
            let mut out = String::new();
            for (i, line) in (text() + "\n").lines().enumerate() {
                out.push_str(if i > 0 { "\n" } else { "" });
                let first = i > 0 || given.is(1, "first");
                if first && (!line.is_empty() || given.is(2, "blank") || i == 0) {
                    out.push_str(&by);
                }
                out.push_str(line);
            }
            Value::text(out)
        }
        "items" => match value {
            Value::Dict(_) => method(value, "items", &Given::default())?,
            Value::Undefined(_) => Value::list(Vec::new()),
            _ => return fail("Can only get item pairs from a mapping."),
        },
        "join" => {
            known(&["d", "attribute"])?;
            let between = given.shown(0, "d", "");
            let mut out = String::new();
            for (i, value) in value.items()?.iter().enumerate() {
                out.push_str(if i > 0 { &between } else { "" });
                match given.get(1, "attribute") {
                    None | Some(Value::None) => value.show(&mut out),
                    Some(path) => follow(value, path)?.show(&mut out),
                }
            }
            Value::text(out)
        }
        "list" => Value::list(value.items()?),
        "lower" => Value::text(text().to_lowercase()),
        "upper" => Value::text(text().to_uppercase()),
        "map" => {
            let mut out = Vec::new();
            let path = given.named.iter().find(|(n, _)| &**n == "attribute");
            for one in some(value)? {
                out.push(match path {
                    Some((_, path)) => match follow(&one, path)? {
                        found @ Value::Undefined(_) => {
                            given.get(9, "default").cloned().unwrap_or(found)
                        }
                        found => found,
                    },
                    None => {
                        let name = given.need(0, "name")?.shown();
                        if !is_filter(&name) {
                            return fail(format!("no filter named '{name}'"));
                        }
                        filter(&name, &one, &given.behind(1))?
                    }
                });
            }
            Value::list(out)
        }
        "max" | "min" => {
            known(&["case_sensitive", "attribute"])?;
            let wanted = match name {
                "max" => Ordering::Greater,
                _ => Ordering::Less,
            };
            let mut best: Option<(Vec<Value>, Value)> = None;
            for one in value.items()? {
                let by = key(
                    &one,
                    given.get(1, "attribute"),
                    given.is(0, "case_sensitive"),
                )?;
                let better = match &best {
                    None => true,
                    Some((best, _)) => order(&by, best)? == wanted,
                };
                if better {
                    best = Some((by, one));
                }
            }
            match best {
                Some((_, best)) => best,
                None => Value::Undefined("No aggregated item, sequence was empty.".into()),
            }
        }
        "select" | "reject" | "selectattr" | "rejectattr" => {
            let skip = usize::from(name.ends_with("attr"));
            let mut out = Vec::new();
            for one in some(value)? {
                let of = match skip {
                    0 => one.clone(),
                    _ => follow(&one, given.need(0, "attribute")?)?,
                };
                let is = match given.all.get(skip) {
                    None => of.is_true(),
                    Some(name) => {
                        let name = name.shown();
                        if !is_test(&name) {
                            return fail(format!("no test named '{name}'"));
                        }
                        test(&name, &of, &given.behind(skip + 1))?
                    }
                };
                if is == name.starts_with("select") {
                    out.push(one);
                }
            }
            Value::list(out)
        }
        "replace" => {
            known(&["old", "new", "count"])?;
            let (old, new) = (given.need(0, "old")?.shown(), given.need(1, "new")?.shown());
            replaced(&text(), &old, &new, given.get(2, "count"))?
        }
        "reverse" => match value {
            Value::Text(text) => Value::text(text.chars().rev().collect::<String>()),
            _ => {
                let mut items = value.items()?;
                items.reverse();
                Value::list(items)
            }
        },
        "round" => {
            known(&["precision", "method"])?;
            let digits = given.int(0, "precision", 0)?;
            let how = given.shown(1, "method", "common");
            let ten = libm::pow(10.0, digits as f64);
            match (value.number(), &*how) {
                (None, _) => return bad(name, value),
                (Some(Number::Int(value)), "common") if digits >= 0 => Value::Int(value),
                (Some(Number::Int(value)), "common") => {
                    Value::Int(number::round(value as f64, digits) as i64)
                }
                (Some(value), "common") => Value::Float(number::round(value.float(), digits)),
                (Some(value), "ceil") => Value::Float(libm::ceil(value.float() * ten) / ten),
                (Some(value), "floor") => Value::Float(libm::floor(value.float() * ten) / ten),
                _ => return fail("method must be common, ceil or floor"),
            }
        }
        "safe" | "string" => Value::text(text()),
        "sort" => {
            known(&["reverse", "case_sensitive", "attribute"])?;
            let mut out = Vec::new();
            for one in value.items()? {
                let by = given.get(2, "attribute");
                out.push((key(&one, by, given.is(1, "case_sensitive"))?, one));
            }
            Value::list(sorted(out, given.is(0, "reverse"))?)
        }
        "sum" => {
            known(&["attribute", "start"])?;
            let mut sum = given.get(1, "start").cloned().unwrap_or(Value::Int(0));
            for one in value.items()? {
                let one = match given.get(0, "attribute") {
                    None | Some(Value::None) => one,
                    Some(path) => follow(&one, path)?,
                };
                sum = calculate("+", &sum, &one)?;
            }
            sum
        }
        "title" => {
            let mut out = String::new();
            let mut begins = true;
            for c in text().chars() {
                match begins {
                    true => out.extend(c.to_uppercase()),
                    false => out.extend(c.to_lowercase()),
                }
                begins = c.is_whitespace() || matches!(c, '-' | '(' | '{' | '[' | '<');
            }
            Value::text(out)
        }
        "tojson" => {
            let mut out = String::new();
            json(value, &mut out, 0)?;
            Value::text(out)
        }
        "trim" => {
            known(&["chars"])?;
            Value::text(stripped(&text(), given.get(0, "chars"), true, true))
        }
        "truncate" => {
            known(&["length", "killwords", "end", "leeway"])?;
            let (text, end) = (text(), given.shown(2, "end", "..."));
            let length = given.int(0, "length", 255)?.max(0) as usize;
            let leeway = given.int(3, "leeway", 5)?.max(0) as usize;
            if value.len().map_or_else(|| bad(name, value), Ok)? <= length + leeway {
                return Ok(value.clone());
            }
            let Some(keep) = length.checked_sub(end.chars().count()) else {
                return fail(format!("expected length >= {}", end.chars().count()));
            };
            let kept: String = text.chars().take(keep).collect();
            let kept = match given.is(1, "killwords") {
                true => &kept,
                false => kept.rsplit_once(' ').map_or(&*kept, |(kept, _)| kept),
            };
            Value::text(kept.to_string() + &end)
        }
        "unique" => {
            known(&["case_sensitive", "attribute"])?;
            let mut seen: Vec<Vec<Value>> = Vec::new();
            let mut out = Vec::new();
            for one in value.items()? {
                let by = key(
                    &one,
                    given.get(1, "attribute"),
                    given.is(0, "case_sensitive"),
                )?;
                by.iter().try_for_each(Value::is_key)?;
                if !seen
                    .iter()
                    .any(|old| old.iter().zip(&by).all(|(a, b)| a.same(b)))
                {
                    seen.push(by);
                    out.push(one);
                }
            }
            Value::list(out)
        }
        "wordcount" => {
            let is_word = |c: char| c == '_' || c.is_alphanumeric();
            let text = text();
            let words = text.split(|c| !is_word(c)).filter(|word| !word.is_empty());
            Value::Int(words.count() as i64)
        }
        _ => return fail(format!("no filter named '{name}'")),
    })
}

/// What is in it, if there is anything to it at all.
fn some(value: &Value) -> Result<Vec<Value>> {
    match value.is_true() {
        true => value.items(),
        false => Ok(Vec::new()),
    }
}

fn bad<T>(what: &str, value: &Value) -> Result<T> {
    match value {
        Value::Undefined(why) => undefined(why),
        _ => fail(format!("bad type for {what}: '{}'", value.kind())),
    }
}

fn replaced(text: &str, old: &str, new: &str, count: Option<&Value>) -> Result<Value> {
    let count = match count {
        None | Some(Value::None) => usize::MAX,
        Some(count) => usize::try_from(count.int()?).unwrap_or(usize::MAX),
    };
    let out = text.replacen(old, new, count);
    match out.len() > 8 * MOST {
        true => fail("this text is too long for a printer"),
        false => Ok(Value::text(out)),
    }
}

fn stripped(text: &str, what: Option<&Value>, left: bool, right: bool) -> String {
    let what = what.and_then(Value::as_text);
    let is = |c: char| what.map_or(c.is_whitespace(), |what| what.contains(c));
    let text = if left {
        text.trim_start_matches(is)
    } else {
        text
    };
    let text = if right {
        text.trim_end_matches(is)
    } else {
        text
    };
    text.into()
}

/// The names that a comparison goes by.
fn sign_of(name: &str) -> Option<&'static str> {
    Some(match name {
        "eq" | "equalto" | "==" => "==",
        "ne" | "!=" => "!=",
        "gt" | "greaterthan" | ">" => ">",
        "ge" | ">=" => ">=",
        "lt" | "lessthan" | "<" => "<",
        "le" | "<=" => "<=",
        _ => return None,
    })
}

pub(crate) fn holds(sign: &str, a: &Value, b: &Value) -> Result<bool> {
    Ok(match sign {
        "==" => a.same(b),
        "!=" => !a.same(b),
        "in" => b.has(a)?,
        "not in" => !b.has(a)?,
        _ => {
            let Some(order) = a.compare(b)? else {
                return Ok(false);
            };
            match sign {
                "<" => order.is_lt(),
                "<=" => order.is_le(),
                ">" => order.is_gt(),
                _ => order.is_ge(),
            }
        }
    })
}

#[inline(never)]
pub(crate) fn test(name: &str, value: &Value, given: &Given) -> Result<bool> {
    if let Some(sign) = sign_of(name) {
        return holds(sign, value, given.need(0, "other")?);
    }
    let takes = matches!(name, "divisibleby" | "in" | "sameas");
    if !takes && !given.all.is_empty() {
        return fail(format!("'{name}' takes nothing"));
    }
    let case = |up: bool| {
        // At least one letter, and none that is the other way.
        let text = value.shown();
        let mut letters = text
            .chars()
            .filter(|c| c.is_uppercase() || c.is_lowercase())
            .peekable();
        letters.peek().is_some() && letters.all(|c| c.is_uppercase() == up)
    };
    let rest = |by: &Value| calculate("%", value, by);
    Ok(match name {
        "boolean" => matches!(value, Value::Bool(_)),
        "callable" => matches!(
            value,
            Value::Function(_) | Value::Method(_) | Value::Macro(_) | Value::Joiner(_)
        ),
        "defined" => !matches!(value, Value::Undefined(_)),
        "undefined" => matches!(value, Value::Undefined(_)),
        "divisibleby" => rest(given.need(0, "num")?)?.same(&Value::Int(0)),
        "even" => rest(&Value::Int(2))?.same(&Value::Int(0)),
        "odd" => rest(&Value::Int(2))?.same(&Value::Int(1)),
        "false" => matches!(value, Value::Bool(false)),
        "true" => matches!(value, Value::Bool(true)),
        "filter" => value.as_text().is_some_and(|name| FILTERS.contains(&name)),
        "test" => value.as_text().is_some_and(|name| TESTS.contains(&name)),
        "float" => matches!(value, Value::Float(_)),
        "integer" => matches!(value, Value::Int(_)),
        "number" => value.number().is_some(),
        "in" => given.need(0, "seq")?.has(value)?,
        "iterable" => value.items().is_ok(),
        "sequence" => value.len().is_some(),
        "lower" => case(false),
        "upper" => case(true),
        "mapping" => matches!(value, Value::Dict(_)),
        "none" => matches!(value, Value::None),
        "sameas" => {
            let other = given.need(0, "other")?;
            value.kind() == other.kind() && value.same(other)
        }
        "string" => matches!(value, Value::Text(_)),
        _ => return fail(format!("no test named '{name}'")),
    })
}

const OF_TEXT: [&str; 33] = [
    "capitalize",
    "center",
    "count",
    "endswith",
    "find",
    "format",
    "index",
    "isalnum",
    "isalpha",
    "isdecimal",
    "isdigit",
    "islower",
    "isnumeric",
    "isspace",
    "isupper",
    "join",
    "ljust",
    "lower",
    "lstrip",
    "partition",
    "removeprefix",
    "removesuffix",
    "replace",
    "rfind",
    "rjust",
    "rsplit",
    "rstrip",
    "split",
    "splitlines",
    "startswith",
    "strip",
    "upper",
    "zfill",
];
const OF_LISTS: [&str; 10] = [
    "append", "clear", "copy", "count", "extend", "index", "insert", "pop", "remove", "reverse",
];
const OF_DICTS: [&str; 8] = [
    "clear",
    "copy",
    "get",
    "items",
    "keys",
    "pop",
    "setdefault",
    "update",
];

/// Whether something can be asked to do this.
pub(crate) fn has_method(value: &Value, name: &str) -> bool {
    match value {
        Value::Text(_) => OF_TEXT.contains(&name) || name == "title",
        Value::List(_) => OF_LISTS.contains(&name) || name == "sort",
        Value::Tuple(_) | Value::Place(_) => matches!(name, "count" | "index"),
        Value::Dict(_) => OF_DICTS.contains(&name) || name == "values",
        Value::Float(_) => name == "is_integer",
        Value::Cycler(_) => matches!(name, "next" | "reset"),
        _ => false,
    }
}

#[inline(never)]
pub(crate) fn method(value: &Value, name: &str, given: &Given) -> Result<Value> {
    match value {
        Value::Text(text) => of_text(text, name, given),
        Value::Float(value) => Ok(Value::Bool(libm::trunc(*value) == *value)),
        Value::Cycler(all) if name == "next" => {
            let at = all.1.get();
            all.1.set((at + 1) % all.0.len().max(1));
            Ok(all.0[at].clone())
        }
        Value::Cycler(all) => {
            all.1.set(0);
            Ok(Value::None)
        }
        Value::Dict(pairs) => {
            let mut pairs = pairs.borrow_mut();
            let pair = |(key, value): &(Value, Value)| {
                Value::Tuple(Rc::new(vec![key.clone(), value.clone()]))
            };
            Ok(match name {
                "items" => Value::list(pairs.iter().map(pair).collect()),
                "keys" => Value::list(pairs.iter().map(|(key, _)| key.clone()).collect()),
                "values" => Value::list(pairs.iter().map(|(_, value)| value.clone()).collect()),
                "copy" => Value::dict(pairs.clone()),
                "clear" => {
                    pairs.clear();
                    Value::None
                }
                "get" | "pop" | "setdefault" => {
                    let key = given.need(0, "key")?;
                    let found = find(&pairs, key).cloned();
                    let otherwise = given.get(1, "default").cloned();
                    match (name, found) {
                        ("pop", Some(found)) => {
                            pairs.retain(|(k, _)| !k.same(key));
                            found
                        }
                        ("pop", None) => match otherwise {
                            Some(value) => value,
                            None => return fail(format!("KeyError: {}", key.repr())),
                        },
                        (_, Some(found)) => found,
                        ("setdefault", None) => {
                            let value = otherwise.unwrap_or(Value::None);
                            put(&mut pairs, key.clone(), value.clone());
                            value
                        }
                        _ => otherwise.unwrap_or(Value::None),
                    }
                }
                _ => {
                    if let Some(Value::Dict(more)) = given.all.first() {
                        let Ok(more) = more.try_borrow() else {
                            return Ok(Value::None);
                        };
                        for (key, value) in more.iter() {
                            put(&mut pairs, key.clone(), value.clone());
                        }
                    }
                    for (key, value) in &given.named {
                        put(&mut pairs, Value::text(&**key), value.clone());
                    }
                    Value::None
                }
            })
        }
        Value::List(items) => of_list(items, name, given),
        _ => {
            let items = value.items()?;
            let wanted = given.need(0, "value")?;
            counted(&items, name, wanted)
        }
    }
}

fn counted(items: &[Value], name: &str, wanted: &Value) -> Result<Value> {
    let mut same = items
        .iter()
        .enumerate()
        .filter(|(_, item)| item.same(wanted));
    match name {
        "count" => Ok(Value::Int(same.count() as i64)),
        _ => match same.next() {
            Some((at, _)) => Ok(Value::Int(at as i64)),
            None => fail(format!("{} is not in list", wanted.repr())),
        },
    }
}

/// Where in a list of `len` this is, from the end if it is less than nothing.
pub(crate) fn place(at: i64, len: usize) -> Option<usize> {
    let at = if at < 0 { at + len as i64 } else { at };
    usize::try_from(at).ok().filter(|at| *at < len)
}

fn of_list(
    items: &Rc<core::cell::RefCell<Vec<Value>>>,
    name: &str,
    given: &Given,
) -> Result<Value> {
    if name == "count" || name == "index" {
        return counted(&items.borrow(), name, given.need(0, "value")?);
    }
    if items.borrow().len() > MOST {
        return fail("this list is too long for a printer");
    }
    match name {
        "append" => {
            let value = given.need(0, "object")?.clone();
            items.borrow_mut().push(value);
        }
        "extend" => {
            let more = given.need(0, "iterable")?.items()?;
            items.borrow_mut().extend(more);
        }
        "insert" => {
            let (at, value) = (given.int(0, "index", 0)?, given.need(1, "object")?);
            let mut items = items.borrow_mut();
            let len = items.len() as i64;
            let at = if at < 0 { at + len } else { at }.clamp(0, len);
            items.insert(at as usize, value.clone());
        }
        "pop" => {
            let at = given.int(0, "index", -1)?;
            let mut items = items.borrow_mut();
            return match place(at, items.len()) {
                Some(at) => Ok(items.remove(at)),
                None => fail("pop index out of range"),
            };
        }
        "remove" => {
            let wanted = given.need(0, "value")?;
            let mut items = items.borrow_mut();
            match items.iter().position(|item| item.same(wanted)) {
                Some(at) => items.remove(at),
                None => return fail("list.remove(x): x not in list"),
            };
        }
        "reverse" => items.borrow_mut().reverse(),
        "clear" => items.borrow_mut().clear(),
        "copy" => return Ok(Value::list(items.borrow().clone())),
        _ => {
            let all = items.borrow().clone().into_iter();
            let all = all.map(|item| (vec![item.clone()], item)).collect();
            let all = sorted(all, given.is(9, "reverse"))?;
            *items.borrow_mut() = all;
        }
    }
    Ok(Value::None)
}

fn of_text(text: &str, name: &str, given: &Given) -> Result<Value> {
    let words = |at: usize| -> Result<Vec<String>> {
        match given.all.get(at) {
            Some(Value::Tuple(all)) => Ok(all.iter().map(Value::shown).collect()),
            Some(Value::Text(one)) => Ok(vec![one.to_string()]),
            Some(other) => fail(format!("must be str, not {}", other.kind())),
            None => fail("missing argument"),
        }
    };
    let word = |at: usize| -> Result<String> { Ok(words(at)?.swap_remove(0)) };
    let all = |is: fn(char) -> bool| Value::Bool(!text.is_empty() && text.chars().all(is));
    let chars = |bytes: usize| Value::Int(text[..bytes].chars().count() as i64);
    let what = given.all.first().filter(|v| !matches!(v, Value::None));
    Ok(match name {
        "capitalize" | "title" | "upper" | "lower" | "replace" if name != "title" => {
            filter(name, &Value::text(text), given)?
        }
        "title" => {
            let mut out = String::new();
            let mut inside = false;
            for c in text.chars() {
                match inside {
                    false => out.extend(c.to_uppercase()),
                    true => out.extend(c.to_lowercase()),
                }
                inside = c.is_alphabetic();
            }
            Value::text(out)
        }
        "center" | "ljust" | "rjust" => {
            let fill = match given.all.len() {
                2 => word(1)?.chars().next().unwrap_or(' '),
                _ => ' ',
            };
            let side = match name {
                "ljust" => Ordering::Less,
                "rjust" => Ordering::Greater,
                _ => Ordering::Equal,
            };
            let width = given.need(0, "width")?.int()?.max(0) as usize;
            Value::text(centered(text, width, fill, side))
        }
        "count" => Value::Int(text.matches(&*word(0)?).count() as i64),
        "endswith" => Value::Bool(words(0)?.iter().any(|end| text.ends_with(&**end))),
        "startswith" => Value::Bool(words(0)?.iter().any(|start| text.starts_with(&**start))),
        "find" | "index" | "rfind" => {
            let word = word(0)?;
            let found = match name {
                "rfind" => text.rfind(&*word),
                _ => text.find(&*word),
            };
            match found {
                Some(at) => chars(at),
                None if name == "index" => return fail("substring not found"),
                None => Value::Int(-1),
            }
        }
        "format" => Value::text(formatted(text, given)?),
        "isalnum" => all(char::is_alphanumeric),
        "isalpha" => all(char::is_alphabetic),
        "isdecimal" | "isdigit" | "isnumeric" => all(|c| c.is_ascii_digit()),
        "isspace" => all(char::is_whitespace),
        "islower" => Value::Bool(test("lower", &Value::text(text), given)?),
        "isupper" => Value::Bool(test("upper", &Value::text(text), given)?),
        "join" => {
            let items = given.need(0, "iterable")?.items()?;
            if let Some(other) = items.iter().find(|item| item.as_text().is_none()) {
                return fail(format!("expected str instance, {} found", other.kind()));
            }
            let items: Vec<String> = items.iter().map(Value::shown).collect();
            Value::text(items.join(text))
        }
        "strip" => Value::text(stripped(text, what, true, true)),
        "lstrip" => Value::text(stripped(text, what, true, false)),
        "rstrip" => Value::text(stripped(text, what, false, true)),
        "partition" => {
            let word = word(0)?;
            let (a, b, c) = match text.split_once(&*word) {
                Some((a, c)) => (a, &*word, c),
                None => (text, "", ""),
            };
            Value::Tuple(Rc::new([a, b, c].map(Value::text).into()))
        }
        "removeprefix" => Value::text(text.strip_prefix(&*word(0)?).unwrap_or(text)),
        "removesuffix" => Value::text(text.strip_suffix(&*word(0)?).unwrap_or(text)),
        "split" | "rsplit" => {
            let most = given.int(1, "maxsplit", -1)?;
            let most = usize::try_from(most).unwrap_or(usize::MAX);
            let by = given.get(0, "sep").filter(|v| !matches!(v, Value::None));
            let right = name == "rsplit";
            Value::list(match by {
                None => at_spaces(text, most, right),
                Some(by) => {
                    let by = by.shown();
                    if by.is_empty() {
                        return fail("empty separator");
                    }
                    let most = most.saturating_add(1);
                    let mut all: Vec<&str> = match right {
                        true => text.rsplitn(most, &*by).collect(),
                        false => text.splitn(most, &*by).collect(),
                    };
                    if right {
                        all.reverse();
                    }
                    all.into_iter().map(Value::text).collect()
                }
            })
        }
        "splitlines" => Value::list(text.lines().map(Value::text).collect()),
        _ => {
            // Zeros behind its sign.
            let width = given.need(0, "width")?.int()?.max(0) as usize;
            let (sign, rest) = match text.starts_with(['-', '+']) {
                true => text.split_at(1),
                false => ("", text),
            };
            let width = width.saturating_sub(sign.len());
            let filled = centered(rest, width, '0', Ordering::Greater);
            Value::text(sign.to_string() + &filled)
        }
    })
}

/// Splits where there is any space, so often at most. What is left then keeps the spaces at
/// its other end.
fn at_spaces(text: &str, most: usize, right: bool) -> Vec<Value> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        rest = match right {
            true => rest.trim_end(),
            false => rest.trim_start(),
        };
        if rest.is_empty() {
            break;
        }
        let at = match right {
            true => rest.rfind(char::is_whitespace),
            false => rest.find(char::is_whitespace),
        };
        let Some(at) = at.filter(|_| out.len() < most) else {
            out.push(Value::text(rest));
            break;
        };
        let (a, b) = rest.split_at(at);
        match right {
            true => {
                out.push(Value::text(b.trim_start()));
                rest = a;
            }
            false => {
                out.push(Value::text(a));
                rest = b;
            }
        }
    }
    if right {
        out.reverse();
    }
    out
}

/// What `%` makes of a text: `"%.2f" % value`.
pub(crate) fn printf(form: &str, what: &Value) -> Result<String> {
    let several = match what {
        Value::Tuple(items) | Value::Place(items) => items.to_vec(),
        _ => vec![what.clone()],
    };
    let mut next = 0;
    let mut take = || -> Result<Value> {
        next += 1;
        match several.get(next - 1) {
            Some(value) => Ok(value.clone()),
            None => fail("not enough arguments for format string"),
        }
    };
    let mut out = String::new();
    let mut rest = form.chars().peekable();
    while let Some(c) = rest.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let mut named = None;
        if rest.next_if_eq(&'(').is_some() {
            let name: String = rest.by_ref().take_while(|c| *c != ')').collect();
            let Value::Dict(pairs) = what else {
                return fail("format requires a mapping");
            };
            named = match find(&pairs.borrow(), &Value::text(&*name)) {
                Some(value) => Some(value.clone()),
                None => return fail(format!("KeyError: '{name}'")),
            };
        }
        let mut spec = Spec::default();
        let (mut left, mut zero) = (false, false);
        while let Some(flag) = rest.next_if(|c| matches!(c, '-' | '+' | ' ' | '#' | '0')) {
            match flag {
                '-' => left = true,
                '0' => zero = true,
                '#' => spec.keep = true,
                '+' => spec.sign = Some('+'),
                _ => spec.sign = spec.sign.or(Some(' ')),
            }
        }
        let mut number = |rest: &mut core::iter::Peekable<core::str::Chars<'_>>| -> Result<i64> {
            if rest.next_if_eq(&'*').is_some() {
                return take()?.int();
            }
            let mut value = 0;
            while let Some(digit) = rest.peek().and_then(|c| c.to_digit(10)) {
                rest.next();
                value = (value * 10 + i64::from(digit)).min(1000);
            }
            Ok(value)
        };
        let width = number(&mut rest)?;
        left |= width < 0;
        spec.width = width.unsigned_abs() as usize;
        if rest.next_if_eq(&'.').is_some() {
            spec.digits = Some(number(&mut rest)?.max(0) as usize);
        }
        if spec.width > 500 || spec.digits.is_some_and(|digits| digits > 100) {
            return fail("this is too wide for a printer");
        }
        while rest.next_if(|c| matches!(c, 'h' | 'l' | 'L')).is_some() {}
        let Some(kind) = rest.next() else {
            return fail("incomplete format");
        };
        if kind == '%' {
            out.push('%');
            continue;
        }
        let value = match named {
            Some(value) => value,
            None => take()?,
        };
        spec.align = if left { Some('<') } else { Some('>') };
        let is_number = matches!(
            kind,
            'd' | 'i' | 'u' | 'o' | 'x' | 'X' | 'e' | 'E' | 'f' | 'F' | 'g' | 'G'
        );
        if zero && !left && is_number {
            (spec.fill, spec.align) = (Some('0'), Some('='));
        }
        spec.kind = Some(kind);
        let done = match kind {
            's' | 'r' | 'a' => {
                spec.kind = None;
                spec.sign = None;
                let text = if kind == 's' {
                    value.shown()
                } else {
                    value.repr()
                };
                spec.text(&text)
            }
            'd' | 'i' | 'u' => match value.number() {
                Some(_) => {
                    let digits = spec.digits.take().unwrap_or(0);
                    let whole = to_int(&value, 10)?.unwrap_or(0);
                    if digits > 0 {
                        let long = format!("{:0digits$}", whole.unsigned_abs());
                        let sign = match (whole < 0, spec.sign) {
                            (true, _) => "-",
                            (_, Some('+')) => "+",
                            (_, Some(_)) => " ",
                            _ => "",
                        };
                        spec.sign = None;
                        spec.kind = None;
                        spec.align = Some(if left { '<' } else { '>' });
                        spec.fill = None;
                        spec.text(&(sign.to_string() + &long))
                    } else {
                        spec.int(whole)
                    }
                }
                None => return bad(&format!("%{kind}, a number is required"), &value),
            },
            'o' | 'x' | 'X' => {
                let whole = value.int()?;
                let prefix = match kind {
                    _ if !spec.keep => "",
                    'o' => "0o",
                    'x' => "0x",
                    _ => "0X",
                };
                spec.digits = None;
                match prefix {
                    "" => spec.int(whole),
                    _ => {
                        let bare = Spec {
                            kind: Some(kind),
                            ..Spec::default()
                        };
                        let bare = bare.int(whole.saturating_abs()).unwrap_or_default();
                        let sign = if whole < 0 { "-" } else { "" };
                        spec.kind = None;
                        spec.align = Some(if left { '<' } else { '>' });
                        spec.fill = None;
                        spec.sign = None;
                        spec.text(&format!("{sign}{prefix}{bare}"))
                    }
                }
            }
            'e' | 'E' | 'f' | 'F' | 'g' | 'G' => match value.number() {
                Some(number) => spec.float(number.float()),
                None => return bad("a number", &value),
            },
            'c' => match &value {
                Value::Text(text) if text.chars().count() == 1 => {
                    spec.kind = None;
                    spec.text(text)
                }
                Value::Int(value) => spec.int(*value),
                _ => return fail("%c requires int or char"),
            },
            _ => return fail(format!("unsupported format character '{kind}'")),
        };
        match done {
            Some(text) => out.push_str(&text),
            None => return fail("this cannot be written like that"),
        }
    }
    let loose = matches!(
        what,
        Value::Dict(_) | Value::List(_) | Value::Range(..) | Value::Undefined(_)
    );
    if next < several.len() && !loose {
        return fail("not all arguments converted during string formatting");
    }
    Ok(out)
}

/// `"{} {name:.2f}".format(...)`.
fn formatted(form: &str, given: &Given) -> Result<String> {
    let mut next = 0;
    let mut out = String::new();
    let mut rest = form;
    while let Some(at) = rest.find(['{', '}']) {
        out.push_str(&rest[..at]);
        let sign = &rest[at..=at];
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix(sign) {
            out.push_str(sign);
            rest = after;
            continue;
        }
        if sign == "}" {
            return fail("Single '}' encountered in format string");
        }
        let mut deep = 0;
        let end = rest.bytes().position(|b| {
            deep += i32::from(b == b'{') - i32::from(b == b'}');
            deep < 0
        });
        let Some(end) = end else {
            return fail("expected '}' before end of string");
        };
        let field = &rest[..end];
        rest = &rest[end + 1..];
        let (field, spec) = field.split_once(':').unwrap_or((field, ""));
        let (field, how) = field.split_once('!').unwrap_or((field, ""));
        let begins = field.find(['.', '[']).unwrap_or(field.len());
        let (first, mut path) = field.split_at(begins);
        let mut value = if first.is_empty() {
            next += 1;
            given.all.get(next - 1)
        } else if let Ok(at) = first.parse::<usize>() {
            given.all.get(at)
        } else {
            given.get(usize::MAX, first)
        }
        .cloned();
        while let Some(of) = value.as_ref().filter(|_| !path.is_empty()) {
            if let Some(after) = path.strip_prefix('.') {
                let end = after.find(['.', '[']).unwrap_or(after.len());
                value = Some(attr(of, &after[..end]));
                path = &after[end..];
            } else {
                let Some((key, after)) = path[1..].split_once(']') else {
                    return fail("Missing ']' in format string");
                };
                value = Some(match key.parse() {
                    Ok(at) => item(of, &Value::Int(at))?,
                    Err(_) => item(of, &Value::text(key))?,
                });
                path = after;
            }
        }
        let Some(value) = value else {
            return fail("Replacement index out of range");
        };
        // The spec may have fields of its own.
        let spec = match spec.contains('{') {
            true => formatted(spec, &given.behind(next))?,
            false => spec.into(),
        };
        let value = match how {
            "" => value,
            "s" => Value::text(value.shown()),
            "r" | "a" => Value::text(value.repr()),
            _ => return fail("Unknown conversion specifier"),
        };
        if spec.is_empty() {
            value.show(&mut out);
            continue;
        }
        let read = Spec::read(&spec);
        let done = read.and_then(|spec| match &value {
            Value::Text(text) => spec.text(text),
            Value::Int(value) => spec.int(*value),
            Value::Bool(value) => spec.int((*value).into()),
            Value::Float(value) => spec.float(*value),
            _ => None,
        });
        match done {
            Some(text) => out.push_str(&text),
            None => {
                return fail(format!(
                    "'{spec}' does not say how to write a {}",
                    value.kind()
                ));
            }
        }
    }
    Ok(out + rest)
}
