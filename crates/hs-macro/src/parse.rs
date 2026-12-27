// SPDX-License-Identifier: AGPL-3.0-or-later

//! The language of Klipper's macros: Jinja's, with `{` and `}` around what is to be written.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use alloc::{format, vec};

use crate::number;
use crate::value::{Error, Result, Value, fail};

/// How deep things may be inside each other. The core with the network has some 60 kB of stack
/// for everything, and each level takes up to one of them here.
const DEEPEST: usize = 16;

#[derive(Clone, Debug, PartialEq)]
enum Token {
    Data(String),
    BlockBegin,
    BlockEnd,
    ShowBegin,
    ShowEnd,
    Name(String),
    Text(String),
    Int(i64),
    Float(f64),
    Sign(&'static str),
}

/// Longer ones first.
const SIGNS: [&str; 26] = [
    "==", "!=", ">=", "<=", "//", "**", "+", "-", "/", "*", "%", "~", "[", "]", "(", ")", "{", "}",
    ">", "<", "=", ".", ":", "|", ",", ";",
];

/// Takes a template apart. With each token comes its line.
fn tokens(source: &str) -> Result<Vec<(Token, u32)>> {
    let source = source.replace("\r\n", "\n");
    let source = source.strip_suffix('\n').unwrap_or(&source);
    let mut out = Vec::new();
    let mut rest = source;
    let line_of = |rest: &str| {
        let gone = &source[..source.len() - rest.len()];
        1 + gone.bytes().filter(|b| *b == b'\n').count() as u32
    };
    loop {
        let Some(at) = rest.find('{') else {
            if !rest.is_empty() {
                out.push((Token::Data(rest.into()), line_of(rest)));
            }
            return Ok(out);
        };
        let (data, tag) = rest.split_at(at);
        let line = line_of(tag);
        let kind = tag.as_bytes().get(1).copied();
        let mut inside = &tag[if matches!(kind, Some(b'%' | b'#')) {
            2
        } else {
            1
        }..];
        let mut data = data;
        if let Some(after) = inside.strip_prefix('-') {
            (inside, data) = (after, data.trim_end());
        } else if let Some(after) = inside.strip_prefix('+') {
            inside = after;
        }
        if !data.is_empty() {
            out.push((Token::Data(data.into()), line_of(rest)));
        }
        if kind == Some(b'#') {
            let end = inside.find("#}");
            let end = end.ok_or_else(|| at_line(line, "a comment has no end"))?;
            rest = match inside[..end].ends_with('-') {
                true => inside[end + 2..].trim_start(),
                false => &inside[end + 2..],
            };
            continue;
        }
        if kind == Some(b'%')
            && let Some(after) = inside.trim_start().strip_prefix("raw")
            && let Some((raw, after)) = until_endraw(after)
        {
            if !raw.is_empty() {
                out.push((Token::Data(raw.into()), line));
            }
            rest = after;
            continue;
        }
        let (begin, end, close) = match kind {
            Some(b'%') => (Token::BlockBegin, Token::BlockEnd, "%}"),
            _ => (Token::ShowBegin, Token::ShowEnd, "}"),
        };
        out.push((begin, line));
        rest = inside;
        let mut open: Vec<u8> = Vec::new();
        loop {
            rest = rest.trim_start();
            let line = line_of(rest);
            if open.is_empty() {
                if let Some(after) = rest.strip_prefix(close) {
                    rest = after;
                    break;
                }
                let strips = rest.strip_prefix('-').and_then(|r| r.strip_prefix(close));
                if let Some(after) = strips {
                    rest = after.trim_start();
                    break;
                }
                if close == "%}"
                    && let Some(after) = rest.strip_prefix("+%}")
                {
                    rest = after;
                    break;
                }
            }
            let Some(first) = rest.bytes().next() else {
                return Err(at_line(line, "something in braces has no end"));
            };
            let (token, len) = token(rest, first).map_err(|why| at_line(line, &why.0))?;
            if let Token::Sign(sign) = token {
                match sign {
                    "(" | "[" | "{" => open.push(sign.as_bytes()[0]),
                    ")" | "]" | "}" => {
                        let wanted = match sign {
                            ")" => b'(',
                            "]" => b'[',
                            _ => b'{',
                        };
                        if open.pop() != Some(wanted) {
                            return Err(at_line(line, &format!("unexpected '{sign}'")));
                        }
                    }
                    _ => {}
                }
            }
            out.push((token, line));
            rest = &rest[len..];
        }
        out.push((end, line_of(rest)));
    }
}

/// What is between `{% raw` and `{% endraw %}`, and what is behind that.
fn until_endraw(after: &str) -> Option<(&str, &str)> {
    let after = after.trim_start();
    let body = match after.strip_prefix("-%}") {
        Some(body) => body.trim_start(),
        None => after.strip_prefix("%}")?,
    };
    let mut from = 0;
    loop {
        let at = from + body[from..].find("{%")?;
        let tag = &body[at + 2..];
        let (strips, tag) = match tag.strip_prefix('-') {
            Some(tag) => (true, tag),
            None => (false, tag.strip_prefix('+').unwrap_or(tag)),
        };
        if let Some(end) = tag.trim_start().strip_prefix("endraw") {
            let end = end.trim_start();
            let raw = &body[..at];
            let raw = if strips { raw.trim_end() } else { raw };
            if let Some(rest) = end.strip_prefix("-%}") {
                return Some((raw, rest.trim_start()));
            }
            if let Some(rest) = end.strip_prefix("%}").or(end.strip_prefix("+%}")) {
                return Some((raw, rest));
            }
        }
        from = at + 2;
    }
}

fn at_line(line: u32, why: &str) -> Error {
    Error(format!("line {line}: {why}"))
}

/// The first token of `rest`, and how long it is.
fn token(rest: &str, first: u8) -> Result<(Token, usize)> {
    let ends = |is: fn(char) -> bool| rest.find(|c| !is(c)).unwrap_or(rest.len());
    if first == b'"' || first == b'\'' {
        let mut skip = false;
        for (i, byte) in rest.bytes().enumerate().skip(1) {
            match byte {
                _ if skip => skip = false,
                b'\\' => skip = true,
                _ if byte == first => return Ok((Token::Text(plain(&rest[1..i])?), i + 1)),
                _ => {}
            }
        }
        return fail("a text has no end");
    }
    if first.is_ascii_digit() {
        return digits(rest);
    }
    if first == b'_' || first.is_ascii_alphabetic() || !first.is_ascii() {
        let len = ends(|c| c == '_' || c.is_alphanumeric());
        if len == 0 {
            return fail("a sign that means nothing here");
        }
        return Ok((Token::Name(rest[..len].into()), len));
    }
    let sign = SIGNS.iter().find(|sign| rest.starts_with(**sign));
    match sign {
        Some(sign) => Ok((Token::Sign(sign), sign.len())),
        None => fail(format!(
            "unexpected '{}'",
            rest.chars().next().unwrap_or(' ')
        )),
    }
}

/// A number: with a point or an exponent it is one with a fraction.
fn digits(rest: &str) -> Result<(Token, usize)> {
    let bytes = rest.as_bytes();
    let run = |mut at: usize| -> usize {
        while at < bytes.len()
            && (bytes[at].is_ascii_digit()
                || bytes[at] == b'_' && bytes.get(at + 1).is_some_and(u8::is_ascii_digit))
        {
            at += 1;
        }
        at
    };
    let is_digit = |at: usize| bytes.get(at).is_some_and(u8::is_ascii_digit);
    if first_two(rest).is_some() {
        let is_part = |c: char| c == '_' || c.is_ascii_alphanumeric();
        let end = rest.find(|c| !is_part(c)).unwrap_or(rest.len());
        if let Some(value) = number::read_int(&rest[..end], 0) {
            return Ok((Token::Int(value), end));
        }
    }
    let whole = run(0);
    let mut end = whole;
    if bytes.get(end) == Some(&b'.') && is_digit(end + 1) {
        end = run(end + 1);
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        if is_digit(end + 1 + sign) {
            end = run(end + 1 + sign);
        }
    }
    let text = rest[..end].replace('_', "");
    if end > whole {
        let value = text.parse().map_err(|_| Error("not a number".into()))?;
        return Ok((Token::Float(value), end));
    }
    if text.len() > 1 && text.starts_with('0') && text.bytes().any(|b| b != b'0') {
        return fail("a number begins with 0");
    }
    match text.parse() {
        Ok(value) => Ok((Token::Int(value), end)),
        Err(_) => fail("a number is too large"),
    }
}

/// Whether it begins as a number to another base does.
fn first_two(rest: &str) -> Option<()> {
    let mut bytes = rest.bytes();
    let is = bytes.next() == Some(b'0') && matches!(bytes.next()? | 32, b'x' | b'o' | b'b');
    is.then_some(())
}

/// A text without its backslashes.
fn plain(text: &str) -> Result<String> {
    let mut out = String::new();
    let mut rest = text.chars();
    while let Some(c) = rest.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(c) = rest.next() else { break };
        let long = match c {
            'x' => 2,
            'u' => 4,
            'U' => 8,
            _ => 0,
        };
        let c = match c {
            '\n' => continue,
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'a' => '\x07',
            'b' => '\x08',
            'f' => '\x0c',
            'v' => '\x0b',
            '\\' | '\'' | '"' => c,
            '0'..='7' => {
                let mut code = c.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    let mut ahead = rest.clone();
                    let Some(digit) = ahead.next().and_then(|c| c.to_digit(8)) else {
                        break;
                    };
                    (code, rest) = (code * 8 + digit, ahead);
                }
                char::from_u32(code).unwrap_or('?')
            }
            _ if long > 0 => {
                let digits: String = rest.by_ref().take(long).collect();
                let code = u32::from_str_radix(&digits, 16).ok();
                match code
                    .filter(|_| digits.len() == long)
                    .and_then(char::from_u32)
                {
                    Some(c) => c,
                    None => return fail(format!("\\{c}{digits} is no character")),
                }
            }
            _ => {
                out.push('\\');
                c
            }
        };
        out.push(c);
    }
    Ok(out)
}

/// What a value is worked out from.
#[derive(Debug)]
pub(crate) enum Expr {
    Const(Value),
    Name(Rc<str>),
    Tuple(Vec<Expr>),
    List(Vec<Expr>),
    Dict(Vec<(Expr, Expr)>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Pos(Box<Expr>),
    Math(&'static str, Box<Expr>, Box<Expr>),
    Join(Vec<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Compare(Box<Expr>, Vec<(&'static str, Expr)>),
    /// The first if the second, or else the last.
    If(Box<(Expr, Expr, Option<Expr>)>),
    Attr(Box<Expr>, Rc<str>),
    Item(Box<Expr>, Box<Expr>),
    Slice(Box<Expr>, Box<[Option<Expr>; 3]>),
    Call(Box<Expr>, Box<Args>),
    /// Without anything before it, it is for what is in a block.
    Filter(Option<Box<Expr>>, Rc<str>, Box<Args>),
    Test(Box<Expr>, Rc<str>, Box<Args>),
}

#[derive(Debug, Default)]
pub(crate) struct Args {
    pub(crate) given: Vec<Expr>,
    pub(crate) named: Vec<(Rc<str>, Expr)>,
    pub(crate) star: Option<Expr>,
    pub(crate) stars: Option<Expr>,
}

/// Where something is put.
#[derive(Debug)]
pub(crate) enum Target {
    Name(Rc<str>),
    /// Something in a namespace.
    In(Rc<str>, Rc<str>),
    Several(Vec<Target>),
}

#[derive(Debug)]
pub(crate) enum Node {
    Text(String),
    Show(Expr, u32),
    For(Box<ForNode>, u32),
    /// Each with what it takes, and last what is left.
    If(Vec<(Expr, Vec<Node>)>, Vec<Node>, u32),
    Set(Target, Expr, u32),
    SetBlock(Target, Option<Expr>, Vec<Node>, u32),
    Macro(Rc<MacroNode>),
    With(Vec<(Target, Expr)>, Vec<Node>, u32),
    Filter(Expr, Vec<Node>, u32),
}

#[derive(Debug)]
pub(crate) struct ForNode {
    pub(crate) target: Target,
    pub(crate) items: Expr,
    pub(crate) test: Option<Expr>,
    pub(crate) body: Vec<Node>,
    pub(crate) otherwise: Vec<Node>,
}

/// `{% macro %}`: a function of a template's own.
#[derive(Debug)]
pub(crate) struct MacroNode {
    pub(crate) name: Rc<str>,
    pub(crate) takes: Vec<(Rc<str>, Option<Expr>)>,
    pub(crate) body: Vec<Node>,
}

pub(crate) fn template(source: &str) -> Result<Vec<Node>> {
    let mut parser = Parser::new(source)?;
    let nodes = parser.nodes(&[])?;
    parser.is_known(0)?;
    match parser.at {
        at if at == parser.tokens.len() => Ok(nodes),
        _ => parser.unexpected(),
    }
}

/// A value as Python writes it: a number, a text, or a list or the like of them.
pub(crate) fn literal(source: &str) -> Result<Value> {
    // The language of the templates is close enough to it, within braces.
    let text = format!("{{ ({source}\n) }}");
    let mut parser = Parser::new(&text)?;
    parser.at = 1;
    let expr = parser.expr()?;
    if parser.next() != Some(&Token::ShowEnd) || parser.at != parser.tokens.len() {
        return parser.unexpected();
    }
    constant(&expr)
}

fn constant(expr: &Expr) -> Result<Value> {
    let all = |items: &[Expr]| items.iter().map(constant).collect::<Result<Vec<_>>>();
    Ok(match expr {
        Expr::Const(value) => value.clone(),
        Expr::Tuple(items) => Value::Tuple(Rc::new(all(items)?)),
        Expr::List(items) => Value::list(all(items)?),
        Expr::Dict(pairs) => {
            let mut out = Vec::new();
            for (key, value) in pairs {
                crate::value::put(&mut out, constant(key)?, constant(value)?);
            }
            Value::dict(out)
        }
        Expr::Neg(value) | Expr::Pos(value) => match (constant(value)?, expr) {
            (Value::Int(value), Expr::Neg(_)) => Value::Int(-value),
            (Value::Float(value), Expr::Neg(_)) => Value::Float(-value),
            (value @ (Value::Int(_) | Value::Float(_)), _) => value,
            _ => return fail("not a value"),
        },
        _ => return fail("not a value"),
    })
}

struct Parser {
    tokens: Vec<(Token, u32)>,
    at: usize,
    depth: usize,
    /// Filters and tests that nobody knows, and where they are. As with Jinja they only
    /// matter where there is an `if` if that comes to them.
    unknown: Vec<Error>,
}

impl Parser {
    fn new(source: &str) -> Result<Self> {
        Ok(Self {
            tokens: tokens(source)?,
            at: 0,
            depth: 0,
            unknown: Vec::new(),
        })
    }

    fn line(&self) -> u32 {
        let at = self.at.min(self.tokens.len().saturating_sub(1));
        self.tokens.get(at).map_or(1, |(_, line)| *line)
    }

    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.at).map(|(token, _)| token)
    }

    fn next(&mut self) -> Option<&Token> {
        self.at += 1;
        self.tokens.get(self.at - 1).map(|(token, _)| token)
    }

    fn fail<T>(&self, why: &str) -> Result<T> {
        Err(at_line(self.line(), why))
    }

    fn unexpected<T>(&self) -> Result<T> {
        let what = match self.peek() {
            None => "end".to_string(),
            Some(Token::Name(name)) => format!("'{name}'"),
            Some(Token::Sign(sign)) => format!("'{sign}'"),
            Some(Token::ShowEnd | Token::BlockEnd) => "end of what is in braces".into(),
            Some(_) => "text or number".into(),
        };
        self.fail(&format!("unexpected {what}"))
    }

    fn is_sign(&self, sign: &str) -> bool {
        matches!(self.peek(), Some(Token::Sign(s)) if *s == sign)
    }

    fn is_name(&self, name: &str) -> bool {
        matches!(self.peek(), Some(Token::Name(n)) if n == name)
    }

    fn takes_sign(&mut self, sign: &str) -> bool {
        let is = self.is_sign(sign);
        self.at += usize::from(is);
        is
    }

    fn takes_name(&mut self, name: &str) -> bool {
        let is = self.is_name(name);
        self.at += usize::from(is);
        is
    }

    fn expect(&mut self, sign: &str) -> Result<()> {
        match self.takes_sign(sign) {
            true => Ok(()),
            false => self.unexpected(),
        }
    }

    fn name(&mut self) -> Result<Rc<str>> {
        match self.peek() {
            Some(Token::Name(name)) => {
                let name = Rc::from(&**name);
                self.at += 1;
                Ok(name)
            }
            _ => self.unexpected(),
        }
    }

    fn block_end(&mut self) -> Result<()> {
        match self.peek() {
            Some(Token::BlockEnd) => {
                self.at += 1;
                Ok(())
            }
            _ => self.unexpected(),
        }
    }

    /// Whether the next is a block that begins with one of these words.
    fn ends(&self, words: &[&str]) -> bool {
        self.peek() == Some(&Token::BlockBegin)
            && matches!(self.tokens.get(self.at + 1), Some((Token::Name(n), _)) if words.contains(&&**n))
    }

    /// Whether it knows all since there were so many that it does not.
    fn is_known(&mut self, since: usize) -> Result<()> {
        match self.unknown.len() > since {
            true => Err(self.unknown.swap_remove(since)),
            false => Ok(()),
        }
    }

    fn deeper<T>(&mut self, inside: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.depth == DEEPEST {
            return self.fail("too much of this is inside something else");
        }
        self.depth += 1;
        let done = inside(self);
        self.depth -= 1;
        done
    }

    /// Everything until a block that begins with one of these words, or to the end.
    fn nodes(&mut self, until: &[&str]) -> Result<Vec<Node>> {
        self.deeper(|now| {
            let mut out = Vec::new();
            while !now.ends(until) {
                let line = now.line();
                match now.peek() {
                    None if until.is_empty() => break,
                    None => return now.fail(&format!("there is no {}", until[0])),
                    Some(Token::Data(text)) => {
                        out.push(Node::Text(text.clone()));
                        now.at += 1;
                    }
                    Some(Token::ShowBegin) => {
                        now.at += 1;
                        out.push(Node::Show(now.tuple(true, None, false)?, line));
                        match now.next() {
                            Some(Token::ShowEnd) => {}
                            _ => {
                                now.at -= 1;
                                return now.unexpected();
                            }
                        }
                    }
                    Some(Token::BlockBegin) => {
                        now.at += 1;
                        out.push(now.statement(line)?);
                    }
                    _ => return now.unexpected(),
                }
            }
            Ok(out)
        })
    }

    /// What is in a block, up to its end, which `until` has.
    fn block(&mut self, until: &str) -> Result<Vec<Node>> {
        self.block_end()?;
        let before = self.unknown.len();
        let body = self.nodes(&[until])?;
        self.is_known(before)?;
        self.at += 2;
        self.block_end()?;
        Ok(body)
    }

    #[inline(never)]
    fn statement(&mut self, line: u32) -> Result<Node> {
        let what = self.name()?;
        Ok(match &*what {
            "if" => {
                let before = self.unknown.len();
                let mut cases = Vec::new();
                let mut otherwise = Vec::new();
                loop {
                    let test = self.tuple(false, None, false)?;
                    self.block_end()?;
                    let body = self.nodes(&["endif", "else", "elif"])?;
                    cases.push((test, body));
                    self.at += 1;
                    if self.takes_name("elif") {
                        continue;
                    }
                    if self.takes_name("else") {
                        self.block_end()?;
                        otherwise = self.nodes(&["endif"])?;
                        self.at += 1;
                    }
                    self.at += 1;
                    self.block_end()?;
                    self.unknown.truncate(before);
                    break Node::If(cases, otherwise, line);
                }
            }
            "for" => {
                let target = self.target()?;
                if !self.takes_name("in") {
                    return self.unexpected();
                }
                let items = self.tuple(false, Some("recursive"), false)?;
                let before = self.unknown.len();
                let test = match self.takes_name("if") {
                    true => Some(self.expr()?),
                    false => None,
                };
                self.is_known(before)?;
                if self.is_name("recursive") {
                    return self.fail("a loop inside itself is not something a printer does");
                }
                self.block_end()?;
                let body = self.nodes(&["endfor", "else"])?;
                self.at += 1;
                let mut otherwise = Vec::new();
                if self.takes_name("else") {
                    self.block_end()?;
                    otherwise = self.nodes(&["endfor"])?;
                    self.at += 1;
                }
                self.is_known(before)?;
                self.at += 1;
                self.block_end()?;
                let all = ForNode {
                    target,
                    items,
                    test,
                    body,
                    otherwise,
                };
                Node::For(Box::new(all), line)
            }
            "set" => {
                let target = self.target()?;
                if self.takes_sign("=") {
                    let value = self.tuple(true, None, false)?;
                    self.block_end()?;
                    return Ok(Node::Set(target, value, line));
                }
                let mut filter = None;
                while self.takes_sign("|") {
                    filter = Some(self.filter(filter)?);
                }
                Node::SetBlock(target, filter, self.block("endset")?, line)
            }
            "with" => {
                let mut sets = Vec::new();
                while self.peek() != Some(&Token::BlockEnd) {
                    if !sets.is_empty() {
                        self.expect(",")?;
                    }
                    let target = Target::Name(self.name()?);
                    self.expect("=")?;
                    sets.push((target, self.expr()?));
                }
                Node::With(sets, self.block("endwith")?, line)
            }
            "filter" => {
                let mut filter = self.filter(None)?;
                while self.takes_sign("|") {
                    filter = self.filter(Some(filter))?;
                }
                Node::Filter(filter, self.block("endfilter")?, line)
            }
            "macro" => {
                let name = self.name()?;
                self.expect("(")?;
                let mut takes: Vec<(Rc<str>, Option<Expr>)> = Vec::new();
                while !self.is_sign(")") {
                    if !takes.is_empty() {
                        self.expect(",")?;
                    }
                    let name = self.name()?;
                    let otherwise = match self.takes_sign("=") {
                        true => Some(self.expr()?),
                        false if takes.last().is_some_and(|(_, value)| value.is_some()) => {
                            return self.fail("something without a default behind one with");
                        }
                        false => None,
                    };
                    takes.push((name, otherwise));
                }
                self.expect(")")?;
                self.block_end()?;
                let before = self.unknown.len();
                let body = self.nodes(&["endmacro"])?;
                self.is_known(before)?;
                self.at += 2;
                // Its name may be there once more.
                if matches!(self.peek(), Some(Token::Name(_))) {
                    self.at += 1;
                }
                self.block_end()?;
                Node::Macro(Rc::new(MacroNode { name, takes, body }))
            }
            _ => {
                self.at -= 1;
                return self.fail(&format!("nobody knows '{what}' here"));
            }
        })
    }

    #[inline(never)]
    fn target(&mut self) -> Result<Target> {
        let mut all = Vec::new();
        let mut several = false;
        loop {
            all.push(match self.takes_sign("(") {
                true => {
                    let inner = self.deeper(Self::target)?;
                    self.expect(")")?;
                    inner
                }
                false => {
                    let name = self.name()?;
                    if ["true", "false", "none", "True", "False", "None"].contains(&&*name) {
                        return self.fail(&format!("'{name}' cannot be set"));
                    }
                    match self.takes_sign(".") {
                        true => Target::In(name, self.name()?),
                        false => Target::Name(name),
                    }
                }
            });
            if !self.takes_sign(",") {
                break;
            }
            several = true;
            if self.is_name("in") || self.is_sign("=") || self.is_sign(")") {
                break;
            }
        }
        match (several, all.len()) {
            (false, 1) => Ok(all.remove(0)),
            _ => Ok(Target::Several(all)),
        }
    }

    /// One thing, or several with commas in between. `whole`: with `if` and `else`.
    #[inline(never)]
    fn tuple(&mut self, whole: bool, end: Option<&str>, parentheses: bool) -> Result<Expr> {
        let mut all = Vec::new();
        let mut several = false;
        loop {
            if !all.is_empty() && !self.takes_sign(",") {
                return self.unexpected();
            }
            let ends = matches!(self.peek(), Some(Token::ShowEnd | Token::BlockEnd))
                || self.is_sign(")")
                || end.is_some_and(|end| self.is_name(end));
            if ends {
                break;
            }
            all.push(match whole {
                true => self.expr()?,
                false => self.deeper(Self::or)?,
            });
            if !self.is_sign(",") {
                break;
            }
            several = true;
        }
        match all.len() {
            1 if !several => Ok(all.remove(0)),
            0 if !parentheses => self.unexpected(),
            _ => Ok(Expr::Tuple(all)),
        }
    }

    fn expr(&mut self) -> Result<Expr> {
        self.deeper(|now| {
            let before = now.unknown.len();
            let mut first = now.or()?;
            while now.takes_name("if") {
                let test = now.or()?;
                let otherwise = match now.takes_name("else") {
                    true => Some(now.expr()?),
                    false => None,
                };
                now.unknown.truncate(before);
                first = Expr::If(Box::new((first, test, otherwise)));
            }
            Ok(first)
        })
    }

    fn or(&mut self) -> Result<Expr> {
        self.binary(1)
    }

    /// What stands between two values here, and how closely it binds them.
    fn sign(&self) -> Option<(u8, &'static str)> {
        let behind = |name: &str| matches!(self.tokens.get(self.at + 1), Some((Token::Name(n), _)) if n == name);
        Some(match self.peek()? {
            Token::Name(name) => match &**name {
                "or" => (1, "or"),
                "and" => (2, "and"),
                "in" => (4, "in"),
                "not" if behind("in") => (4, "not in"),
                _ => return None,
            },
            Token::Sign(sign) => match *sign {
                "==" | "!=" | "<" | "<=" | ">" | ">=" => (4, sign),
                "+" | "-" => (5, sign),
                "~" => (6, sign),
                "*" | "/" | "//" | "%" => (7, sign),
                "**" => (8, sign),
                _ => return None,
            },
            _ => return None,
        })
    }

    /// A value, with all that is bound to it at least so closely. One function for all of
    /// them, for the sake of the stack.
    fn binary(&mut self, least: u8) -> Result<Expr> {
        let mut nots = 0;
        while least <= 3 && self.takes_name("not") {
            nots += 1;
        }
        let mut left = match nots {
            0 => self.unary(true)?,
            _ => self.binary(4)?,
        };
        for _ in 0..nots {
            left = Expr::Not(Box::new(left));
        }
        while let Some((bound, sign)) = self.sign().filter(|(bound, _)| *bound >= least) {
            // These go on for as long as there are more of them.
            let mut compared = Vec::new();
            let mut joined = Vec::new();
            let mut sign = Some(sign);
            while let Some(now) = sign.take() {
                self.at += if now == "not in" { 2 } else { 1 };
                let right = self.binary(bound + 1)?;
                match bound {
                    4 => compared.push((now, right)),
                    6 => joined.push(right),
                    _ => {
                        let (a, b) = (Box::new(left), Box::new(right));
                        left = match now {
                            "or" => Expr::Or(a, b),
                            "and" => Expr::And(a, b),
                            _ => Expr::Math(now, a, b),
                        };
                        break;
                    }
                }
                let next = self.sign().filter(|(next, _)| *next == bound);
                sign = next.map(|(_, sign)| sign);
            }
            if !compared.is_empty() {
                left = Expr::Compare(Box::new(left), compared);
            }
            if !joined.is_empty() {
                joined.insert(0, left);
                left = Expr::Join(joined);
            }
        }
        Ok(left)
    }

    #[inline(never)]
    fn unary(&mut self, filters: bool) -> Result<Expr> {
        let value = if self.takes_sign("-") {
            Expr::Neg(Box::new(self.deeper(|now| now.unary(false))?))
        } else if self.takes_sign("+") {
            Expr::Pos(Box::new(self.deeper(|now| now.unary(false))?))
        } else {
            self.primary()?
        };
        let mut value = self.postfix(value)?;
        if !filters {
            return Ok(value);
        }
        loop {
            if self.takes_sign("|") {
                value = self.filter(Some(value))?;
            } else if self.takes_name("is") {
                value = self.test(value)?;
            } else if self.is_sign("(") {
                let args = self.args()?;
                value = Expr::Call(Box::new(value), Box::new(args));
            } else {
                break;
            }
        }
        Ok(value)
    }

    #[inline(never)]
    fn primary(&mut self) -> Result<Expr> {
        let token = match self.peek() {
            Some(token) => token.clone(),
            None => return self.unexpected(),
        };
        self.at += 1;
        Ok(match token {
            Token::Name(name) => match &*name {
                "true" | "True" => Expr::Const(Value::Bool(true)),
                "false" | "False" => Expr::Const(Value::Bool(false)),
                "none" | "None" => Expr::Const(Value::None),
                _ => Expr::Name(Rc::from(name)),
            },
            Token::Text(mut text) => {
                while let Some(Token::Text(more)) = self.peek() {
                    text.push_str(more);
                    self.at += 1;
                }
                Expr::Const(Value::text(text))
            }
            Token::Int(value) => Expr::Const(Value::Int(value)),
            Token::Float(value) => Expr::Const(Value::Float(value)),
            Token::Sign("(") => {
                let inside = self.tuple(true, None, true)?;
                self.expect(")")?;
                inside
            }
            Token::Sign("[") => self.list()?,
            Token::Sign("{") => self.dict()?,
            _ => {
                self.at -= 1;
                return self.unexpected();
            }
        })
    }

    #[inline(never)]
    fn list(&mut self) -> Result<Expr> {
        let mut items = Vec::new();
        while !self.is_sign("]") {
            if !items.is_empty() {
                self.expect(",")?;
                if self.is_sign("]") {
                    break;
                }
            }
            items.push(self.expr()?);
        }
        self.expect("]")?;
        Ok(Expr::List(items))
    }

    #[inline(never)]
    fn dict(&mut self) -> Result<Expr> {
        let mut pairs = Vec::new();
        while !self.is_sign("}") {
            if !pairs.is_empty() {
                self.expect(",")?;
                if self.is_sign("}") {
                    break;
                }
            }
            let key = self.expr()?;
            self.expect(":")?;
            pairs.push((key, self.expr()?));
        }
        self.expect("}")?;
        Ok(Expr::Dict(pairs))
    }

    #[inline(never)]
    fn postfix(&mut self, mut value: Expr) -> Result<Expr> {
        loop {
            if self.takes_sign(".") {
                match self.next() {
                    Some(Token::Name(name)) => {
                        value = Expr::Attr(Box::new(value), Rc::from(&**name));
                    }
                    Some(Token::Int(index)) => {
                        let index = Expr::Const(Value::Int(*index));
                        value = Expr::Item(Box::new(value), Box::new(index));
                    }
                    _ => {
                        self.at -= 1;
                        return self.unexpected();
                    }
                }
            } else if self.takes_sign("[") {
                value = self.subscript(value)?;
                self.expect("]")?;
            } else if self.is_sign("(") {
                let args = self.args()?;
                value = Expr::Call(Box::new(value), Box::new(args));
            } else {
                return Ok(value);
            }
        }
    }

    #[inline(never)]
    fn subscript(&mut self, of: Expr) -> Result<Expr> {
        let mut parts = [None, None, None];
        let mut at = 0;
        loop {
            if !self.is_sign(":") && !self.is_sign("]") {
                parts[at] = Some(self.expr()?);
            }
            if at == 2 || !self.takes_sign(":") {
                break;
            }
            at += 1;
        }
        if at > 0 {
            return Ok(Expr::Slice(Box::new(of), Box::new(parts)));
        }
        match parts[0].take() {
            Some(first) if self.is_sign(",") => {
                let mut all = vec![first];
                while self.takes_sign(",") {
                    all.push(self.expr()?);
                }
                Ok(Expr::Item(Box::new(of), Box::new(Expr::Tuple(all))))
            }
            Some(index) => Ok(Expr::Item(Box::new(of), Box::new(index))),
            // Jinja takes that for an empty tuple, and finds nothing there.
            None => Ok(Expr::Item(Box::new(of), Box::new(Expr::Tuple(Vec::new())))),
        }
    }

    #[inline(never)]
    fn args(&mut self) -> Result<Args> {
        self.expect("(")?;
        let mut args = Args::default();
        let mut any = false;
        while !self.is_sign(")") {
            if any {
                self.expect(",")?;
                if self.is_sign(")") {
                    break;
                }
            }
            any = true;
            let is_named = matches!(self.peek(), Some(Token::Name(_)))
                && matches!(self.tokens.get(self.at + 1), Some((Token::Sign("="), _)));
            if self.takes_sign("**") {
                args.stars = Some(self.expr()?);
            } else if args.stars.is_some() {
                return self.unexpected();
            } else if self.takes_sign("*") {
                args.star = Some(self.expr()?);
            } else if is_named {
                let name = self.name()?;
                self.at += 1;
                args.named.push((name, self.expr()?));
            } else if args.named.is_empty() && args.star.is_none() {
                args.given.push(self.expr()?);
            } else {
                return self.unexpected();
            }
        }
        self.expect(")")?;
        Ok(args)
    }

    #[inline(never)]
    fn filter(&mut self, of: Option<Expr>) -> Result<Expr> {
        let name = self.name()?;
        if !crate::filters::is_filter(&name) {
            let why = format!("no filter named '{name}'");
            self.unknown.push(at_line(self.line(), &why));
        }
        let args = match self.is_sign("(") {
            true => self.args()?,
            false => Args::default(),
        };
        Ok(Expr::Filter(of.map(Box::new), name, Box::new(args)))
    }

    #[inline(never)]
    fn test(&mut self, of: Expr) -> Result<Expr> {
        let not = self.takes_name("not");
        let name = self.name()?;
        if !crate::filters::is_test(&name) {
            let why = format!("no test named '{name}'");
            self.unknown.push(at_line(self.line(), &why));
        }
        let begins = match self.peek() {
            Some(Token::Name(name)) => !matches!(&**name, "else" | "or" | "and"),
            Some(Token::Text(_) | Token::Int(_) | Token::Float(_)) => true,
            Some(Token::Sign(sign)) => matches!(*sign, "[" | "{"),
            _ => false,
        };
        let args = if self.is_sign("(") {
            self.args()?
        } else if begins {
            if self.is_name("is") {
                return self.unexpected();
            }
            let value = self.primary()?;
            Args {
                given: vec![self.postfix(value)?],
                ..Args::default()
            }
        } else {
            Args::default()
        };
        let test = Expr::Test(Box::new(of), name, Box::new(args));
        Ok(if not { Expr::Not(Box::new(test)) } else { test })
    }
}
