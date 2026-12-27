// SPDX-License-Identifier: AGPL-3.0-or-later

//! What there is in a template: numbers, words, lists of them, and what the printer is like.

use alloc::borrow::ToOwned;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use alloc::{format, vec};
use core::cell::RefCell;
use core::cmp::Ordering;

use crate::number;
use crate::parse::MacroNode;

/// Why a template cannot be worked out.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Error(pub String);

pub(crate) type Result<T> = core::result::Result<T, Error>;

pub(crate) fn fail<T>(why: impl Into<String>) -> Result<T> {
    Err(Error(why.into()))
}

/// Names and what they stand for, in the order in which they came.
pub(crate) type Pairs = Vec<(Value, Value)>;

/// Something that a template works with. Lists are shared, as with Python: what is put into
/// one is there for everybody who has it.
#[derive(Clone, Debug)]
pub(crate) enum Value {
    /// Nothing goes by some name, and this is how to say so. It is as good as empty, until
    /// something is asked of it.
    Undefined(Rc<str>),
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Text(Rc<str>),
    List(Rc<RefCell<Vec<Value>>>),
    Tuple(Rc<Vec<Value>>),
    /// X, Y, Z and E, by these names too.
    Place(Rc<Vec<Value>>),
    Dict(Rc<RefCell<Pairs>>),
    /// What a template can write to from inside a loop.
    Namespace(Rc<RefCell<Pairs>>),
    Range(i64, i64, i64),
    /// The printer: `printer.toolhead` and the like.
    Printer,
    Loop(Rc<LoopState>),
    /// One of the functions that there are for all templates.
    Function(&'static str),
    /// A function that belongs to something.
    Method(Rc<(Value, String)>),
    Macro(Rc<MacroNode>),
    /// One after the other of these, and where it is.
    Cycler(Rc<(Vec<Value>, core::cell::Cell<usize>)>),
    /// Nothing the first time, and this from then on.
    Joiner(Rc<(Value, core::cell::Cell<bool>)>),
}

/// What `loop` is in a loop.
#[derive(Debug)]
pub(crate) struct LoopState {
    pub(crate) index: usize,
    pub(crate) items: Rc<Vec<Value>>,
    pub(crate) depth: usize,
    /// What `loop.changed` was told last.
    pub(crate) last: Rc<RefCell<Option<Vec<Value>>>>,
}

impl Value {
    pub(crate) fn text(text: impl Into<String>) -> Self {
        Self::Text(Rc::from(text.into()))
    }

    pub(crate) fn list(items: Vec<Self>) -> Self {
        Self::List(Rc::new(RefCell::new(items)))
    }

    pub(crate) fn dict(pairs: Pairs) -> Self {
        Self::Dict(Rc::new(RefCell::new(pairs)))
    }

    /// A dictionary with these names.
    pub(crate) fn named<const N: usize>(pairs: [(&str, Self); N]) -> Self {
        Self::dict(pairs.map(|(name, value)| (Self::text(name), value)).into())
    }

    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Undefined(_) => "Undefined",
            Self::None => "NoneType",
            Self::Bool(_) => "bool",
            Self::Int(_) => "int",
            Self::Float(_) => "float",
            Self::Text(_) => "str",
            Self::List(_) => "list",
            Self::Tuple(_) | Self::Place(_) => "tuple",
            Self::Dict(_) => "dict",
            Self::Namespace(_) => "Namespace",
            Self::Range(..) => "range",
            Self::Printer => "printer",
            Self::Loop(_) => "LoopContext",
            Self::Function(_) | Self::Method(_) => "function",
            Self::Macro(_) => "Macro",
            Self::Cycler(_) => "Cycler",
            Self::Joiner(_) => "Joiner",
        }
    }

    /// Whether `if` goes for it.
    pub(crate) fn is_true(&self) -> bool {
        match self {
            Self::Undefined(_) | Self::None => false,
            Self::Bool(value) => *value,
            Self::Int(value) => *value != 0,
            Self::Float(value) => *value != 0.0,
            Self::Text(text) => !text.is_empty(),
            Self::List(items) => !items.borrow().is_empty(),
            Self::Tuple(items) | Self::Place(items) => !items.is_empty(),
            Self::Dict(pairs) => !pairs.borrow().is_empty(),
            Self::Range(..) => self.len().is_some_and(|len| len > 0),
            _ => true,
        }
    }

    pub(crate) fn len(&self) -> Option<usize> {
        Some(match self {
            Self::Undefined(_) => 0,
            Self::Text(text) => text.chars().count(),
            Self::List(items) => items.borrow().len(),
            Self::Tuple(items) | Self::Place(items) => items.len(),
            Self::Dict(pairs) => pairs.borrow().len(),
            Self::Range(from, to, step) => {
                let (from, to, step) = (i128::from(*from), i128::from(*to), i128::from(*step));
                let count = match step > 0 {
                    true => (to - from + step - 1).div_euclid(step),
                    false => (from - to - step - 1).div_euclid(-step),
                };
                count.clamp(0, i64::MAX.into()) as usize
            }
            _ => return None,
        })
    }

    /// As a number, if it is one. What is true is 1.
    pub(crate) fn number(&self) -> Option<Number> {
        match self {
            Self::Bool(value) => Some(Number::Int((*value).into())),
            Self::Int(value) => Some(Number::Int(*value)),
            Self::Float(value) => Some(Number::Float(*value)),
            _ => None,
        }
    }

    pub(crate) fn int(&self) -> Result<i64> {
        match self.number() {
            Some(Number::Int(value)) => Ok(value),
            _ => fail(format!(
                "'{}' object cannot be interpreted as an integer",
                self.kind()
            )),
        }
    }

    pub(crate) fn as_text(&self) -> Option<&str> {
        match self {
            Self::Text(text) => Some(text),
            _ => None,
        }
    }

    /// As it stands in what a template comes to.
    pub(crate) fn show(&self, out: &mut String) {
        match self {
            Self::Undefined(_) => {}
            Self::Text(text) => out.push_str(text),
            _ => self.write(out, 0),
        }
    }

    pub(crate) fn shown(&self) -> String {
        let mut out = String::new();
        self.show(&mut out);
        out
    }

    /// As Python would have it in a program.
    pub(crate) fn write(&self, out: &mut String, depth: usize) {
        if depth > 8 {
            // It may well be inside itself.
            out.push_str("...");
            return;
        }
        let all = |out: &mut String, items: &[Self]| {
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                item.write(out, depth + 1);
            }
        };
        match self {
            Self::Undefined(_) => out.push_str("Undefined"),
            Self::None => out.push_str("None"),
            Self::Bool(true) => out.push_str("True"),
            Self::Bool(false) => out.push_str("False"),
            Self::Int(value) => out.push_str(&value.to_string()),
            Self::Float(value) => out.push_str(&number::float(*value)),
            Self::Text(text) => quote(text, out),
            Self::List(items) => {
                out.push('[');
                all(out, &items.borrow());
                out.push(']');
            }
            Self::Tuple(items) => {
                out.push('(');
                all(out, items);
                out.push_str(if items.len() == 1 { ",)" } else { ")" });
            }
            Self::Place(items) => {
                out.push_str("Coord(");
                for (i, (name, item)) in ["x", "y", "z", "e"].iter().zip(&**items).enumerate() {
                    out.push_str(if i > 0 { ", " } else { "" });
                    out.push_str(name);
                    out.push('=');
                    item.write(out, depth + 1);
                }
                out.push(')');
            }
            Self::Dict(pairs) => {
                out.push('{');
                for (i, (key, value)) in pairs.borrow().iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    key.write(out, depth + 1);
                    out.push_str(": ");
                    value.write(out, depth + 1);
                }
                out.push('}');
            }
            Self::Namespace(pairs) => {
                out.push_str("<Namespace ");
                Self::Dict(pairs.clone()).write(out, depth + 1);
                out.push('>');
            }
            Self::Range(from, to, 1) => out.push_str(&format!("range({from}, {to})")),
            Self::Range(from, to, step) => out.push_str(&format!("range({from}, {to}, {step})")),
            _ => out.push_str(&format!("<{}>", self.kind())),
        }
    }

    pub(crate) fn repr(&self) -> String {
        let mut out = String::new();
        self.write(&mut out, 0);
        out
    }

    /// Whether two are the same: numbers of any kind by what they come to.
    pub(crate) fn same(&self, other: &Self) -> bool {
        self.same_at(other, 0)
    }

    fn same_at(&self, other: &Self, depth: usize) -> bool {
        if depth > 16 {
            return false;
        }
        let all = |a: &[Self], b: &[Self]| {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.same_at(b, depth + 1))
        };
        if let (Some(a), Some(b)) = (self.number(), other.number()) {
            return a.compare(b) == Some(Ordering::Equal);
        }
        match (self, other) {
            (Self::Undefined(_), Self::Undefined(_)) | (Self::None, Self::None) => true,
            (Self::Text(a), Self::Text(b)) => a == b,
            (Self::List(a), Self::List(b)) => Rc::ptr_eq(a, b) || all(&a.borrow(), &b.borrow()),
            (Self::Tuple(a) | Self::Place(a), Self::Tuple(b) | Self::Place(b)) => all(a, b),
            (Self::Dict(a), Self::Dict(b)) => {
                let (a, b) = (a.borrow(), b.borrow());
                a.len() == b.len()
                    && a.iter().all(|(key, value)| {
                        find(&b, key).is_some_and(|other| value.same_at(other, depth + 1))
                    })
            }
            (Self::Range(..), Self::Range(..)) => self.items().is_ok_and(|a| {
                let b = other.items().unwrap_or_default();
                all(&a, &b)
            }),
            _ => false,
        }
    }

    /// Which of the two comes first.
    pub(crate) fn compare(&self, other: &Self) -> Result<Option<Ordering>> {
        if let (Some(a), Some(b)) = (self.number(), other.number()) {
            return Ok(a.compare(b));
        }
        let lists = |a: &[Self], b: &[Self]| {
            for (a, b) in a.iter().zip(b) {
                if !a.same(b) {
                    return a.compare(b);
                }
            }
            Ok(Some(a.len().cmp(&b.len())))
        };
        match (self, other) {
            (Self::Text(a), Self::Text(b)) => Ok(Some(a.cmp(b))),
            (Self::List(a), Self::List(b)) => lists(&a.borrow(), &b.borrow()),
            (Self::Tuple(a) | Self::Place(a), Self::Tuple(b) | Self::Place(b)) => lists(a, b),
            (Self::Undefined(name), _) | (_, Self::Undefined(name)) => undefined(name),
            _ => fail(format!(
                "'<' not supported between instances of '{}' and '{}'",
                self.kind(),
                other.kind()
            )),
        }
    }

    /// Everything in it, one after the other.
    pub(crate) fn items(&self) -> Result<Vec<Self>> {
        Ok(match self {
            Self::Undefined(_) => Vec::new(),
            Self::Text(text) => text.chars().map(Self::text).collect(),
            Self::List(items) => items.borrow().clone(),
            Self::Tuple(items) | Self::Place(items) => items.to_vec(),
            Self::Dict(pairs) => pairs.borrow().iter().map(|(key, _)| key.clone()).collect(),
            Self::Range(from, _, step) => {
                let len = self.len().unwrap_or(0);
                if len > MOST {
                    return fail("this range is too long for a printer");
                }
                (0..len as i64)
                    .map(|i| Self::Int(from + i * step))
                    .collect()
            }
            _ => return fail(format!("'{}' object is not iterable", self.kind())),
        })
    }

    /// Whether a dictionary may have it as a key: what can change may not.
    pub(crate) fn is_key(&self) -> Result<()> {
        match self {
            Self::List(_) | Self::Dict(_) => fail(format!("unhashable type: '{}'", self.kind())),
            Self::Tuple(items) | Self::Place(items) => items.iter().try_for_each(Self::is_key),
            _ => Ok(()),
        }
    }

    pub(crate) fn has(&self, what: &Self) -> Result<bool> {
        Ok(match self {
            Self::Text(text) => match what {
                Self::Text(what) => text.contains(&**what),
                Self::Undefined(name) => return undefined(name),
                _ => {
                    return fail(format!(
                        "'in <string>' requires string as left operand, not {}",
                        what.kind()
                    ));
                }
            },
            Self::Dict(pairs) => {
                what.is_key()?;
                find(&pairs.borrow(), what).is_some()
            }
            Self::Range(..) | Self::List(_) | Self::Tuple(_) | Self::Place(_) => {
                self.items()?.iter().any(|item| item.same(what))
            }
            Self::Undefined(_) => false,
            _ => {
                return fail(format!(
                    "argument of type '{}' is not iterable",
                    self.kind()
                ));
            }
        })
    }
}

/// The most of anything in one go.
pub(crate) const MOST: usize = 10_000;

pub(crate) fn undefined<T>(why: &str) -> Result<T> {
    fail(why)
}

pub(crate) fn find<'a>(pairs: &'a [(Value, Value)], key: &Value) -> Option<&'a Value> {
    let mut found = pairs.iter().filter(|(k, _)| k.same(key));
    found.next().map(|(_, value)| value)
}

/// Has `key` stand for something from now on.
pub(crate) fn put(pairs: &mut Pairs, key: Value, value: Value) {
    match pairs.iter_mut().find(|(k, _)| k.same(&key)) {
        Some((_, old)) => *old = value,
        None => pairs.push((key, value)),
    }
}

/// A word in quotes, as Python writes it.
fn quote(text: &str, out: &mut String) {
    let mark = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    out.push(mark);
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ if c == mark => {
                out.push('\\');
                out.push(c);
            }
            '\0'..='\x1f' | '\x7f' => out.push_str(&format!("\\x{:02x}", c as u32)),
            _ => out.push(c),
        }
    }
    out.push(mark);
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum Number {
    Int(i64),
    Float(f64),
}

impl Number {
    pub(crate) fn float(self) -> f64 {
        match self {
            Self::Int(value) => value as f64,
            Self::Float(value) => value,
        }
    }

    pub(crate) fn compare(self, other: Self) -> Option<Ordering> {
        match (self, other) {
            (Self::Int(a), Self::Int(b)) => Some(a.cmp(&b)),
            _ => self.float().partial_cmp(&other.float()),
        }
    }
}

/// What two things come to.
pub(crate) fn calculate(sign: &'static str, a: &Value, b: &Value) -> Result<Value> {
    use Number::{Float, Int};
    if let (Some(a), Some(b)) = (a.number(), b.number()) {
        let whole = |value: Option<i64>| match value {
            Some(value) => Ok(Value::Int(value)),
            None => fail("a number is too large"),
        };
        let nothing = match b {
            Int(b) => b == 0,
            Float(b) => b == 0.0,
        };
        if nothing && matches!(sign, "/" | "//" | "%") {
            return fail("division by zero");
        }
        return match (sign, a, b) {
            ("+", Int(a), Int(b)) => whole(a.checked_add(b)),
            ("-", Int(a), Int(b)) => whole(a.checked_sub(b)),
            ("*", Int(a), Int(b)) => whole(a.checked_mul(b)),
            ("//", Int(a), Int(b)) => {
                let down = (a % b != 0) && ((a < 0) != (b < 0));
                whole(a.checked_div(b).map(|q| q - i64::from(down)))
            }
            ("%", Int(a), Int(b)) => {
                let rest = a.wrapping_rem(b);
                let other_way = rest != 0 && ((rest < 0) != (b < 0));
                Ok(Value::Int(if other_way { rest + b } else { rest }))
            }
            ("**", Int(a), Int(b)) if b >= 0 => {
                whole(u32::try_from(b).ok().and_then(|b| a.checked_pow(b)))
            }
            _ => {
                let (a, b) = (a.float(), b.float());
                Ok(Value::Float(match sign {
                    "+" => a + b,
                    "-" => a - b,
                    "*" => a * b,
                    "/" => a / b,
                    "//" => {
                        // From the rest, as Python has it: it may be off by a hair else.
                        let (_, down) = rest(a, b);
                        down
                    }
                    "%" => rest(a, b).0,
                    _ => {
                        if a == 0.0 && b < 0.0 {
                            return fail("0.0 cannot be raised to a negative power");
                        }
                        let power = libm::pow(a, b);
                        if power.is_nan() && !a.is_nan() && !b.is_nan() {
                            return fail("this power is not a real number");
                        }
                        if power.is_infinite() && a.is_finite() && b.is_finite() {
                            return fail("a number is too large");
                        }
                        power
                    }
                }))
            }
        };
    }
    let again = |text: &str, count: i64| {
        let count = count.max(0) as usize;
        match text.len().saturating_mul(count) > MOST {
            true => fail("this text is too long for a printer"),
            false => Ok(Value::text(text.repeat(count))),
        }
    };
    match (sign, a, b) {
        ("%", Value::Text(form), _) => crate::filters::printf(form, b).map(Value::text),
        (_, Value::Undefined(name), _) | (_, _, Value::Undefined(name)) => undefined(name),
        ("+", Value::Text(a), Value::Text(b)) => Ok(Value::text((**a).to_owned() + b)),
        ("*", Value::Text(text), count) | ("*", count, Value::Text(text))
            if matches!(count, Value::Int(_) | Value::Bool(_)) =>
        {
            again(text, count.int()?)
        }
        ("+", Value::List(a), Value::List(b)) => {
            let mut both = a.borrow().clone();
            both.extend(b.borrow().iter().cloned());
            Ok(Value::list(both))
        }
        ("+", Value::Tuple(a) | Value::Place(a), Value::Tuple(b) | Value::Place(b)) => {
            Ok(Value::Tuple(Rc::new([&a[..], &b[..]].concat())))
        }
        ("*", Value::List(items), count) | ("*", count, Value::List(items))
            if matches!(count, Value::Int(_) | Value::Bool(_)) =>
        {
            let items = items.borrow();
            let count = count.int()?.max(0) as usize;
            if items.len().saturating_mul(count) > MOST {
                return fail("this list is too long for a printer");
            }
            Ok(Value::list(vec![&items[..]; count].concat()))
        }
        ("*", Value::Tuple(items) | Value::Place(items), count)
        | ("*", count, Value::Tuple(items) | Value::Place(items))
            if matches!(count, Value::Int(_) | Value::Bool(_)) =>
        {
            let count = count.int()?.max(0) as usize;
            if items.len().saturating_mul(count) > MOST {
                return fail("this list is too long for a printer");
            }
            Ok(Value::Tuple(Rc::new(vec![&items[..]; count].concat())))
        }
        _ => fail(format!(
            "unsupported operand type(s) for {}: '{}' and '{}'",
            if sign == "**" { "** or pow()" } else { sign },
            a.kind(),
            b.kind()
        )),
    }
}

/// What is left of `a` by `b`, with the sign of `b`, and how often that goes into it.
fn rest(a: f64, b: f64) -> (f64, f64) {
    let mut rest = libm::fmod(a, b);
    let mut times = (a - rest) / b;
    if rest != 0.0 {
        if (b < 0.0) != (rest < 0.0) {
            rest += b;
            times -= 1.0;
        }
    } else {
        rest = libm::copysign(0.0, b);
    }
    let times = match times != 0.0 {
        true => {
            let down = libm::floor(times);
            if times - down > 0.5 { down + 1.0 } else { down }
        }
        false => libm::copysign(0.0, a / b),
    };
    (rest, times)
}
