// SPDX-License-Identifier: AGPL-3.0-or-later

//! Works a template out.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::{format, vec};
use core::cell::{Cell, RefCell};

use crate::filters::{self, Given};
use crate::parse::{Args, Expr, ForNode, MacroNode, Node, Target};
use crate::value::{Error, LoopState, MOST, Result, Value, calculate, fail, find, put, undefined};

/// How deep values may be inside each other: each takes less than half a kilobyte of stack.
/// A sum of many counts as one inside the other.
const DEEPEST: usize = 40;
/// The most that a template may take: values worked out, and bytes written.
const EFFORT: u32 = 200_000;
const LONGEST: usize = 64 * 1024;

type Names = Vec<(Rc<str>, Value)>;

/// The functions that every template has.
const FUNCTIONS: [&str; 10] = [
    "render",
    "range",
    "dict",
    "namespace",
    "cycler",
    "joiner",
    "action_respond_info",
    "action_raise_error",
    "action_emergency_stop",
    "action_call_remote_method",
];

/// What a template sees of what is not its own.
pub(crate) trait Sees {
    /// `printer.name`, if there is such a thing.
    fn object(&self, name: &str) -> Option<Value>;
    /// All that there are.
    fn objects(&self) -> Vec<String>;
    /// Has people know something.
    fn say(&self, _text: &str) {}
    /// What another template comes to, by its name.
    fn renders(&self, name: &str, _told: Vec<(Rc<str>, Value)>) -> Result<String> {
        fail(format!("Unknown display_template '{name}'"))
    }
}

pub(crate) struct Run<'a> {
    printer: &'a dyn Sees,
    /// What stands for what: the innermost last.
    scopes: Vec<Names>,
    effort: u32,
    depth: usize,
    /// Whether everything is to be turned off at once.
    pub(crate) stops: bool,
}

/// Works a template out with these names.
pub(crate) fn render(nodes: &[Node], names: Names, printer: &dyn Sees) -> Result<(String, bool)> {
    let mut run = Run {
        printer,
        scopes: vec![names, Vec::new()],
        effort: 0,
        depth: 0,
        stops: false,
    };
    let mut out = String::new();
    run.nodes(nodes, &mut out)?;
    Ok((out, run.stops))
}

fn missing(value: &Value, name: &str) -> Value {
    let what = match value {
        Value::Printer => "printer",
        _ => value.kind(),
    };
    Value::Undefined(format!("'{what} object' has no attribute '{name}'").into())
}

/// `value.name`.
pub(crate) fn attr(value: &Value, name: &str) -> Value {
    if filters::has_method(value, name) {
        return Value::Method(Rc::new((value.clone(), name.into())));
    }
    let found = match value {
        Value::Dict(pairs) | Value::Namespace(pairs) => {
            find(&pairs.borrow(), &Value::text(name)).cloned()
        }
        Value::Place(items) => {
            let at = ["x", "y", "z", "e"].iter().position(|n| *n == name);
            at.and_then(|at| items.get(at).cloned())
        }
        Value::Cycler(all) if name == "current" => {
            all.0.get(all.1.get() % all.0.len().max(1)).cloned()
        }
        Value::Loop(state) => of_loop(value, state, name),
        _ => None,
    };
    found.unwrap_or_else(|| missing(value, name))
}

fn of_loop(value: &Value, state: &LoopState, name: &str) -> Option<Value> {
    let (at, len) = (state.index, state.items.len());
    let nothing = |why: &str| Value::Undefined(why.into());
    Some(match name {
        "index" => Value::Int(at as i64 + 1),
        "index0" => Value::Int(at as i64),
        "revindex" => Value::Int((len - at) as i64),
        "revindex0" => Value::Int((len - at) as i64 - 1),
        "first" => Value::Bool(at == 0),
        "last" => Value::Bool(at + 1 == len),
        "length" => Value::Int(len as i64),
        "depth" => Value::Int(state.depth as i64),
        "depth0" => Value::Int(state.depth as i64 - 1),
        "previtem" => match at.checked_sub(1).and_then(|at| state.items.get(at)) {
            Some(item) => item.clone(),
            None => nothing("there is no previous item"),
        },
        "nextitem" => match state.items.get(at + 1) {
            Some(item) => item.clone(),
            None => nothing("there is no next item"),
        },
        "cycle" | "changed" => Value::Method(Rc::new((value.clone(), name.into()))),
        _ => return None,
    })
}

/// `value[key]`.
pub(crate) fn item(value: &Value, key: &Value) -> Result<Value> {
    if let Value::Undefined(why) = value {
        return undefined(why);
    }
    let at = |len: usize| match key {
        Value::Int(at) => filters::place(*at, len),
        Value::Bool(at) => filters::place((*at).into(), len),
        _ => None,
    };
    let found = match value {
        Value::Dict(pairs) => find(&pairs.borrow(), key).cloned(),
        Value::List(items) => {
            let items = items.borrow();
            at(items.len()).map(|at| items[at].clone())
        }
        Value::Tuple(items) | Value::Place(items) => at(items.len()).map(|at| items[at].clone()),
        Value::Text(text) => {
            let at = at(text.chars().count());
            at.and_then(|at| text.chars().nth(at)).map(Value::text)
        }
        Value::Range(from, _, step) => {
            let at = at(value.len().unwrap_or(0));
            at.map(|at| Value::Int(from + at as i64 * step))
        }
        _ => None,
    };
    Ok(match (found, key) {
        (Some(found), _) => found,
        (None, Value::Text(name)) => attr(value, name),
        (None, _) => missing(value, &key.shown()),
    })
}

/// A part of something, as Python has it.
fn slice(value: &Value, parts: [Option<i64>; 3]) -> Result<Value> {
    if let Value::Undefined(why) = value {
        return undefined(why);
    }
    let items = match value {
        Value::Dict(_) | Value::Namespace(_) => return fail("a dict has no parts by number"),
        _ => value.items()?,
    };
    let (len, step) = (items.len() as i64, parts[2].unwrap_or(1));
    if step == 0 {
        return fail("slice step cannot be zero");
    }
    let (low, high) = if step > 0 { (0, len) } else { (-1, len - 1) };
    let clip = |at: Option<i64>, otherwise: i64| match at {
        None => otherwise,
        Some(at) => if at < 0 { at + len } else { at }.clamp(low, high),
    };
    let ends = if step > 0 { (low, high) } else { (high, low) };
    let (mut at, end) = (clip(parts[0], ends.0), clip(parts[1], ends.1));
    let mut out = Vec::new();
    while (step > 0 && at < end) || (step < 0 && at > end) {
        out.push(items[at as usize].clone());
        at = at.saturating_add(step);
    }
    Ok(match value {
        Value::Text(_) => Value::text(out.iter().map(Value::shown).collect::<String>()),
        Value::Tuple(_) | Value::Place(_) => Value::Tuple(Rc::new(out)),
        _ => Value::list(out),
    })
}

impl Run<'_> {
    fn spend(&mut self, by: u32) -> Result<()> {
        self.effort += by;
        match self.effort > EFFORT {
            true => fail("this takes too long for a printer"),
            false => Ok(()),
        }
    }

    fn deeper<T>(&mut self, inside: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth == DEEPEST {
            return fail("too much of this is inside something else");
        }
        self.depth += 1;
        let done = inside(self);
        self.depth -= 1;
        done
    }

    fn set(&mut self, name: Rc<str>, value: Value) {
        if let Some(scope) = self.scopes.last_mut() {
            match scope.iter_mut().find(|(n, _)| *n == name) {
                Some((_, old)) => *old = value,
                None => scope.push((name, value)),
            }
        }
    }

    fn get(&self, name: &str) -> Value {
        let mut all = self.scopes.iter().rev().flatten();
        if let Some((_, value)) = all.find(|(n, _)| &**n == name) {
            return value.clone();
        }
        if name == "printer" {
            return Value::Printer;
        }
        match FUNCTIONS.iter().find(|function| **function == name) {
            Some(function) => Value::Function(function),
            None => Value::Undefined(format!("'{name}' is undefined").into()),
        }
    }

    fn assign(&mut self, target: &Target, value: Value) -> Result<()> {
        match target {
            Target::Name(name) => self.set(name.clone(), value),
            Target::In(name, key) => match self.get(name) {
                Value::Namespace(pairs) => {
                    put(&mut pairs.borrow_mut(), Value::text(&**key), value);
                }
                _ => return fail("cannot assign attribute on non-namespace object"),
            },
            Target::Several(targets) => {
                let items = value.items()?;
                if items.len() != targets.len() {
                    return fail(format!(
                        "there are {} values for {} names",
                        items.len(),
                        targets.len()
                    ));
                }
                for (target, item) in targets.iter().zip(items) {
                    self.assign(target, item)?;
                }
            }
        }
        Ok(())
    }

    fn nodes(&mut self, nodes: &[Node], out: &mut String) -> Result<()> {
        self.deeper(|now| {
            for node in nodes {
                now.spend(1)?;
                if out.len() > LONGEST {
                    return fail("this is too long for a printer");
                }
                now.node(node, out)?;
            }
            Ok(())
        })
    }

    /// What is in a block, by itself.
    fn block(&mut self, body: &[Node], filter: Option<&Expr>, scoped: bool) -> Result<Value> {
        let mut out = String::new();
        if scoped {
            self.scopes.push(Vec::new());
        }
        let done = self.nodes(body, &mut out);
        if scoped {
            self.scopes.pop();
        }
        done?;
        let out = Value::text(out);
        match filter {
            Some(filter) => self.filtered(filter, Some(out)),
            None => Ok(out),
        }
    }

    fn node(&mut self, node: &Node, out: &mut String) -> Result<()> {
        // An error from inside a block has the line that it is on already.
        let at = |line: &u32| {
            let line = *line;
            move |why: Error| match why.0.starts_with("line ") {
                true => why,
                false => Error(format!("line {line}: {}", why.0)),
            }
        };
        match node {
            Node::Text(text) => out.push_str(text),
            Node::Show(expr, line) => self.expr(expr).map_err(at(line))?.show(out),
            Node::If(cases, otherwise, line) => {
                for (test, body) in cases {
                    if self.expr(test).map_err(at(line))?.is_true() {
                        return self.nodes(body, out);
                    }
                }
                self.nodes(otherwise, out)?;
            }
            Node::Set(target, expr, line) => {
                let value = self.expr(expr).map_err(at(line))?;
                self.assign(target, value).map_err(at(line))?;
            }
            Node::SetBlock(target, filter, body, line) => {
                let value = self.block(body, filter.as_ref(), true).map_err(at(line))?;
                self.assign(target, value).map_err(at(line))?;
            }
            Node::Filter(filter, body, line) => {
                let value = self.block(body, Some(filter), true).map_err(at(line))?;
                value.show(out);
            }
            Node::With(sets, body, line) => {
                let mut names = Vec::new();
                for (target, expr) in sets {
                    let value = self.expr(expr).map_err(at(line))?;
                    if let Target::Name(name) = target {
                        names.push((name.clone(), value));
                    }
                }
                self.scopes.push(names);
                let done = self.nodes(body, out);
                self.scopes.pop();
                done?;
            }
            Node::Macro(node) => {
                let name = node.name.clone();
                self.set(name, Value::Macro(node.clone()));
            }
            Node::For(all, line) => self.each(all, out).map_err(at(line))?,
        }
        Ok(())
    }

    fn each(&mut self, all: &ForNode, out: &mut String) -> Result<()> {
        let mut items = self.expr(&all.items)?.items()?;
        if let Some(test) = &all.test {
            let mut kept = Vec::new();
            for item in items {
                self.scopes.push(Vec::new());
                let is = self
                    .assign(&all.target, item.clone())
                    .and_then(|()| self.expr(test));
                self.scopes.pop();
                if is?.is_true() {
                    kept.push(item);
                }
            }
            items = kept;
        }
        if items.is_empty() {
            return self.nodes(&all.otherwise, out);
        }
        let loops = self.scopes.iter().flatten();
        let depth = 1 + loops.filter(|(_, v)| matches!(v, Value::Loop(_))).count();
        let (items, last) = (Rc::new(items), Rc::default());
        for index in 0..items.len() {
            let state = LoopState {
                index,
                items: items.clone(),
                depth,
                last: Rc::clone(&last),
            };
            let names = vec![("loop".into(), Value::Loop(Rc::new(state)))];
            self.scopes.push(names);
            let done = self
                .assign(&all.target, items[index].clone())
                .and_then(|()| self.nodes(&all.body, out));
            self.scopes.pop();
            done?;
        }
        Ok(())
    }

    fn expr(&mut self, expr: &Expr) -> Result<Value> {
        self.spend(1)?;
        if let Expr::Const(value) = expr {
            return Ok(value.clone());
        }
        if let Expr::Name(name) = expr {
            return Ok(self.get(name));
        }
        self.deeper(|now| now.worked_out(expr))
    }

    fn all(&mut self, items: &[Expr]) -> Result<Vec<Value>> {
        items.iter().map(|item| self.expr(item)).collect()
    }

    /// Each kind has a function of its own: they go through each other for what is inside, and
    /// only what is needed is to take a part of the stack.
    fn worked_out(&mut self, expr: &Expr) -> Result<Value> {
        Ok(match expr {
            Expr::Const(value) => value.clone(),
            Expr::Name(name) => self.get(name),
            Expr::Not(value) => Value::Bool(!self.expr(value)?.is_true()),
            Expr::And(a, b) => match self.expr(a)? {
                a if !a.is_true() => a,
                _ => self.expr(b)?,
            },
            Expr::Or(a, b) => match self.expr(a)? {
                a if a.is_true() => a,
                _ => self.expr(b)?,
            },
            Expr::Filter(..) => self.filtered(expr, None)?,
            Expr::Tuple(_) | Expr::List(_) | Expr::Dict(_) | Expr::Join(_) => self.several(expr)?,
            Expr::Neg(_) | Expr::Pos(_) => self.signed(expr)?,
            Expr::Compare(..) => self.compared(expr)?,
            Expr::If(_) => self.chosen(expr)?,
            Expr::Attr(..) | Expr::Item(..) | Expr::Slice(..) => self.part(expr)?,
            Expr::Call(..) => self.called(expr)?,
            Expr::Test(..) => self.tested(expr)?,
            Expr::Math(..) => self.sum(expr)?,
        })
    }

    /// What is made of several.
    #[inline(never)]
    fn several(&mut self, expr: &Expr) -> Result<Value> {
        Ok(match expr {
            Expr::Tuple(items) => Value::Tuple(Rc::new(self.all(items)?)),
            Expr::List(items) => Value::list(self.all(items)?),
            Expr::Dict(pairs) => {
                let mut out = Vec::new();
                for (key, value) in pairs {
                    let key = self.expr(key)?;
                    key.is_key()?;
                    put(&mut out, key, self.expr(value)?);
                }
                Value::dict(out)
            }
            Expr::Join(items) => {
                let mut out = String::new();
                for item in items {
                    self.expr(item)?.show(&mut out);
                }
                Value::text(out)
            }
            _ => Value::None,
        })
    }

    /// A number with a sign before it.
    #[inline(never)]
    fn signed(&mut self, expr: &Expr) -> Result<Value> {
        Ok(match expr {
            Expr::Neg(value) => match self.expr(value)? {
                Value::Float(value) => Value::Float(-value),
                value if value.number().is_some() => Value::Int(-value.int()?),
                Value::Undefined(why) => return undefined(&why),
                value => {
                    return fail(format!("bad operand type for unary -: '{}'", value.kind()));
                }
            },
            Expr::Pos(value) => match self.expr(value)? {
                Value::Bool(value) => Value::Int(value.into()),
                value if value.number().is_some() => value,
                Value::Undefined(why) => return undefined(&why),
                value => {
                    return fail(format!("bad operand type for unary +: '{}'", value.kind()));
                }
            },
            _ => Value::None,
        })
    }

    /// Whether things are to each other as is said.
    #[inline(never)]
    fn compared(&mut self, expr: &Expr) -> Result<Value> {
        Ok(match expr {
            Expr::Compare(first, rest) => {
                let mut left = self.expr(first)?;
                for (sign, right) in rest {
                    let right = self.expr(right)?;
                    let holds = match (&right, *sign) {
                        (Value::Printer, "in") => self.has_object(&left),
                        (Value::Printer, "not in") => !self.has_object(&left),
                        _ => filters::holds(sign, &left, &right)?,
                    };
                    if !holds {
                        return Ok(Value::Bool(false));
                    }
                    left = right;
                }
                Value::Bool(true)
            }
            _ => Value::None,
        })
    }

    /// One of two.
    #[inline(never)]
    fn chosen(&mut self, expr: &Expr) -> Result<Value> {
        Ok(match expr {
            Expr::If(all) => {
                let (first, test, otherwise) = &**all;
                match (self.expr(test)?.is_true(), otherwise) {
                    (true, _) => self.expr(first)?,
                    (false, Some(otherwise)) => self.expr(otherwise)?,
                    (false, None) => Value::Undefined(
                        "the inline if-expression evaluated to false and no else section was \
                         defined."
                            .into(),
                    ),
                }
            }
            _ => Value::None,
        })
    }

    /// A part of something.
    #[inline(never)]
    fn part(&mut self, expr: &Expr) -> Result<Value> {
        Ok(match expr {
            Expr::Attr(of, name) => match self.expr(of)? {
                Value::Undefined(why) => return undefined(&why),
                Value::Printer => self.object(name),
                of => attr(&of, name),
            },
            Expr::Item(of, key) => {
                let of = self.expr(of)?;
                let key = self.expr(key)?;
                match (&of, &key) {
                    (Value::Printer, _) => self.object(key.shown().trim()),
                    _ => item(&of, &key)?,
                }
            }
            Expr::Slice(of, parts) => {
                let of = self.expr(of)?;
                let mut found = [None; 3];
                for (found, part) in found.iter_mut().zip(&**parts) {
                    if let Some(part) = part {
                        *found = match self.expr(part)? {
                            Value::None => None,
                            value => Some(value.int()?),
                        };
                    }
                }
                slice(&of, found)?
            }
            _ => Value::None,
        })
    }

    /// What a function comes to.
    #[inline(never)]
    fn called(&mut self, expr: &Expr) -> Result<Value> {
        Ok(match expr {
            Expr::Call(what, args) => {
                let what = self.expr(what)?;
                let given = self.given(args)?;
                self.call(&what, given)?
            }
            _ => Value::None,
        })
    }

    /// What a test says.
    #[inline(never)]
    fn tested(&mut self, expr: &Expr) -> Result<Value> {
        Ok(match expr {
            Expr::Test(of, name, args) => {
                let of = self.expr(of)?;
                let given = self.given(args)?;
                match (&**name, given.all.first()) {
                    ("in", Some(Value::Printer)) => Value::Bool(self.has_object(&of)),
                    _ => Value::Bool(filters::test(name, &of, &given)?),
                }
            }
            _ => Value::None,
        })
    }

    /// What two come to.
    #[inline(never)]
    fn sum(&mut self, expr: &Expr) -> Result<Value> {
        Ok(match expr {
            Expr::Math(sign, a, b) => {
                let a = self.expr(a)?;
                calculate(sign, &a, &self.expr(b)?)?
            }
            _ => Value::None,
        })
    }

    /// A filter, of what is before it or else of what is in its block.
    #[inline(never)]
    fn filtered(&mut self, expr: &Expr, block: Option<Value>) -> Result<Value> {
        let Expr::Filter(of, name, args) = expr else {
            return self.expr(expr);
        };
        let of = match of {
            Some(of) => self.deeper(|now| now.filtered(of, block))?,
            None => block.unwrap_or(Value::text("")),
        };
        self.spend(1 + of.len().unwrap_or(0).min(MOST) as u32 / 8)?;
        let given = self.given(args)?;
        let of = match of {
            Value::Printer => self.object_names(),
            of => of,
        };
        filters::filter(name, &of, &given)
    }

    fn given(&mut self, args: &Args) -> Result<Given> {
        let mut given = Given {
            all: self.all(&args.given)?,
            named: Vec::new(),
        };
        if let Some(star) = &args.star {
            given.all.extend(self.expr(star)?.items()?);
        }
        for (name, value) in &args.named {
            given.named.push((name.clone(), self.expr(value)?));
        }
        if let Some(stars) = &args.stars {
            match self.expr(stars)? {
                Value::Dict(pairs) => {
                    let pairs = pairs.borrow();
                    let named = pairs.iter().map(|(k, v)| (k.shown().into(), v.clone()));
                    given.named.extend(named);
                }
                _ => return fail("argument after ** must be a mapping"),
            }
        }
        Ok(given)
    }

    fn object(&self, name: &str) -> Value {
        let found = self.printer.object(name);
        found.unwrap_or_else(|| missing(&Value::Printer, name))
    }

    fn has_object(&self, name: &Value) -> bool {
        self.printer.object(name.shown().trim()).is_some()
    }

    fn object_names(&self) -> Value {
        Value::list(
            self.printer
                .objects()
                .into_iter()
                .map(Value::text)
                .collect(),
        )
    }

    #[inline(never)]
    fn call(&mut self, what: &Value, given: Given) -> Result<Value> {
        self.spend(4)?;
        match what {
            Value::Undefined(why) => undefined(why),
            Value::Method(of) => match &of.0 {
                Value::Loop(state) => self.of_loop(state, &of.1, given),
                value => filters::method(value, &of.1, &given),
            },
            Value::Function(name) => self.function(name, given),
            Value::Macro(node) => self.deeper(|now| now.own(node, given)),
            Value::Joiner(all) => Ok(match all.1.replace(true) {
                true => all.0.clone(),
                false => Value::text(""),
            }),
            _ => fail(format!("'{}' object is not callable", what.kind())),
        }
    }

    fn of_loop(&mut self, state: &LoopState, name: &str, given: Given) -> Result<Value> {
        if name == "cycle" {
            return match given.all.is_empty() {
                true => fail("no items for cycling given"),
                false => Ok(given.all[state.index % given.all.len()].clone()),
            };
        }
        let last = state.last.replace(Some(given.all.clone()));
        let same = last.is_some_and(|last| {
            last.len() == given.all.len() && last.iter().zip(&given.all).all(|(a, b)| a.same(b))
        });
        Ok(Value::Bool(!same))
    }

    fn function(&mut self, name: &str, given: Given) -> Result<Value> {
        let named = |given: &Given| {
            let mut pairs = match given.all.first() {
                Some(Value::Dict(pairs)) => pairs.borrow().clone(),
                _ => Vec::new(),
            };
            for (name, value) in &given.named {
                put(&mut pairs, Value::text(&**name), value.clone());
            }
            pairs
        };
        Ok(match name {
            "range" => {
                let all: Vec<i64> = given.all.iter().map(Value::int).collect::<Result<_>>()?;
                match all[..] {
                    [to] => Value::Range(0, to, 1),
                    [from, to] => Value::Range(from, to, 1),
                    [_, _, 0] => return fail("range() arg 3 must not be zero"),
                    [from, to, step] => Value::Range(from, to, step),
                    _ => return fail("range expected 1 to 3 arguments"),
                }
            }
            "dict" => Value::dict(named(&given)),
            "namespace" => Value::Namespace(Rc::new(RefCell::new(named(&given)))),
            "cycler" if given.all.is_empty() => {
                return fail("at least one item has to be provided");
            }
            "cycler" => Value::Cycler(Rc::new((given.all, Cell::new(0)))),
            "joiner" => {
                let between = given.get(0, "sep").cloned().unwrap_or(Value::text(", "));
                Value::Joiner(Rc::new((between, Cell::new(false))))
            }
            "action_raise_error" => {
                return fail(given.all.first().map(Value::shown).unwrap_or_default());
            }
            "action_emergency_stop" => {
                self.stops = true;
                Value::text("")
            }
            "render" => {
                let name = given.all.first().map(Value::shown).unwrap_or_default();
                let told = given.named.iter().map(|(k, v)| (Rc::from(&**k), v.clone()));
                Value::text(self.printer.renders(&name, told.collect())?)
            }
            "action_respond_info" => {
                let text = given.all.first().map(Value::shown).unwrap_or_default();
                self.printer.say(&text);
                Value::text("")
            }
            _ => Value::text(""),
        })
    }

    /// A function of the template's own.
    fn own(&mut self, node: &MacroNode, given: Given) -> Result<Value> {
        let mut names: Names = Vec::new();
        for (i, (name, otherwise)) in node.takes.iter().enumerate() {
            let value = match (given.get(i, name), otherwise) {
                (Some(value), _) => value.clone(),
                (None, Some(otherwise)) => self.expr(otherwise)?,
                (None, None) => {
                    Value::Undefined(format!("parameter '{name}' was not provided").into())
                }
            };
            names.push((name.clone(), value));
        }
        if given.all.len() > node.takes.len() {
            return fail(format!(
                "macro '{}' takes not more than {} argument(s)",
                node.name,
                node.takes.len()
            ));
        }
        // It sees what is outside of every loop, and what it was given.
        let mut outer = self.scopes.split_off(2.min(self.scopes.len()));
        self.scopes.push(names);
        let mut out = String::new();
        let done = self.nodes(&node.body, &mut out);
        self.scopes.pop();
        self.scopes.append(&mut outer);
        done.map(|()| Value::text(out))
    }
}
