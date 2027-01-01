//! PO-file localization.
//!
//! One locale is selected per server with `OPENBERRY_LOCALE` (default `en`).
//! PO files in the repository `locales/` directory are embedded at build time.
//! PO files in `OPENBERRY_LOCALES_DIR` (default `DATA_DIR/locales`) override
//! embedded files with the same locale, so self-hosters can add translations
//! without rebuilding.

use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

pub const DEFAULT_LOCALE: &str = "en";
pub const LOCALE_ENV: &str = "OPENBERRY_LOCALE";
pub const LOCALES_DIR_ENV: &str = "OPENBERRY_LOCALES_DIR";

include!(concat!(env!("OUT_DIR"), "/embedded_locales.rs"));

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    plural_id: Option<String>,
    forms: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Catalog {
    messages: HashMap<String, Entry>,
    plural_rule: PluralRule,
    fallback: HashMap<String, Entry>,
    fallback_plural: PluralRule,
}

impl Catalog {
    fn empty() -> Self {
        Self {
            messages: HashMap::new(),
            plural_rule: PluralRule::default(),
            fallback: HashMap::new(),
            fallback_plural: PluralRule::default(),
        }
    }

    pub fn from_po(_locale: &str, source: &str) -> Result<Self, String> {
        let parsed = parse_po(source)?;
        let plural_rule = parsed.plural_rule;
        let mut messages = HashMap::new();

        for message in parsed.messages {
            if message.msgid.is_empty() {
                continue;
            }
            let key = message_key(message.msgctxt.as_deref(), &message.msgid);
            let forms = if message.msgid_plural.is_some() {
                let mut forms = Vec::new();
                let mut expected = 0usize;
                for (index, text) in message.plural_forms {
                    while expected < index {
                        forms.push(String::new());
                        expected += 1;
                    }
                    forms.push(text);
                    expected += 1;
                }
                forms
            } else {
                vec![message.msgstr.unwrap_or_default()]
            };
            messages.insert(
                key,
                Entry {
                    plural_id: message.msgid_plural,
                    forms,
                },
            );
        }

        Ok(Self {
            messages,
            plural_rule,
            fallback: HashMap::new(),
            fallback_plural: PluralRule::default(),
        })
    }

    fn set_fallback(&mut self, fallback: Self) {
        self.fallback = fallback.messages;
        self.fallback_plural = fallback.plural_rule;
    }

    /// Translate a message key. Missing or empty translations fall back to the
    /// English catalog.
    pub fn translate(&self, msgid: &str) -> String {
        self.translate_ctx(None, msgid)
    }

    pub fn translate_ctx(&self, msgctxt: Option<&str>, msgid: &str) -> String {
        let key = message_key(msgctxt, msgid);
        self.messages
            .get(&key)
            .and_then(|entry| entry.forms.first())
            .filter(|value| !value.is_empty())
            .or_else(|| {
                self.fallback
                    .get(&key)
                    .and_then(|entry| entry.forms.first())
                    .filter(|value| !value.is_empty())
            })
            .cloned()
            .unwrap_or_else(|| msgid.to_string())
    }

    /// Translate a plural message key. The selected plural form comes from the
    /// catalog header's `Plural-Forms` expression; missing entries use the
    /// English plural rule and text.
    pub fn translate_plural(&self, key: &str, count: i64) -> String {
        self.translate_plural_ctx(None, key, count)
    }

    pub fn translate_plural_ctx(&self, msgctxt: Option<&str>, key: &str, count: i64) -> String {
        let lookup = message_key(msgctxt, key);
        if let Some(form) = self.form_for(&self.messages, &self.plural_rule, &lookup, count) {
            return form;
        }
        if let Some(form) =
            self.form_for(&self.fallback, &self.fallback_plural, &lookup, count)
        {
            return form;
        }
        key.to_string()
    }

    fn form_for(
        &self,
        map: &HashMap<String, Entry>,
        rule: &PluralRule,
        key: &str,
        count: i64,
    ) -> Option<String> {
        let entry = map.get(key)?;
        if entry.forms.len() <= 1 && entry.plural_id.is_none() {
            return entry
                .forms
                .first()
                .filter(|value| !value.is_empty())
                .cloned();
        }
        let index = rule.index(count, entry.forms.len());
        entry
            .forms
            .get(index)
            .filter(|value| !value.is_empty())
            .cloned()
    }

    /// JSON catalog for browser-side strings. `messages` holds the selected
    /// locale; `fallback` holds English strings for missing or incomplete keys.
    pub fn client_json(&self, requested_locale: &str) -> String {
        let mut messages = serde_json::Map::new();
        for (key, entry) in &self.messages {
            insert_client_entry(&mut messages, key, entry);
        }
        let mut fallback = serde_json::Map::new();
        for (key, entry) in &self.fallback {
            let selected_complete = self
                .messages
                .get(key)
                .is_some_and(|selected| entry_is_complete(selected));
            if !selected_complete {
                insert_client_entry(&mut fallback, key, entry);
            }
        }
        let payload = serde_json::json!({
            "locale": requested_locale,
            "nplurals": self.plural_rule.nplurals,
            "plural": self.plural_rule.source,
            "fallback_plural": self.fallback_plural.source,
            "messages": messages,
            "fallback": fallback,
        });
        // Prevent a translation from closing the inline <script> element.
        payload
            .to_string()
            .replace('<', "\\u003c")
            .replace('>', "\\u003e")
            .replace('&', "\\u0026")
    }
}

fn entry_is_complete(entry: &Entry) -> bool {
    !entry.forms.is_empty() && entry.forms.iter().all(|form| !form.is_empty())
}

fn insert_client_entry(
    map: &mut serde_json::Map<String, serde_json::Value>,
    key: &str,
    entry: &Entry,
) {
    if entry.forms.iter().all(|form| form.is_empty()) {
        return;
    }
    if entry.plural_id.is_some() || entry.forms.len() > 1 {
        let values: Vec<serde_json::Value> = entry
            .forms
            .iter()
            .map(|form| serde_json::Value::String(form.clone()))
            .collect();
        map.insert(key.to_string(), serde_json::Value::Array(values));
    } else if let Some(form) = entry.forms.first() {
        map.insert(key.to_string(), serde_json::Value::String(form.clone()));
    }
}

fn message_key(msgctxt: Option<&str>, msgid: &str) -> String {
    match msgctxt {
        Some(context) if !context.is_empty() => format!("{context}\u{4}{msgid}"),
        _ => msgid.to_string(),
    }
}

/// Replace named `{placeholders}`. Unknown placeholders stay unchanged so a
/// bad translation is visible, not silently truncated.
pub fn interpolate(template: &str, args: &[(&str, String)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let name = &after[..close];
        if is_placeholder_name(name) {
            if let Some((_, value)) = args.iter().find(|(key, _)| *key == name) {
                out.push_str(value);
                rest = &after[close + 1..];
                continue;
            }
        }
        out.push('{');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn is_placeholder_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '-')
}

// ---------------------------------------------------------------------------
// PO parser
// ---------------------------------------------------------------------------

struct ParsedPo {
    messages: Vec<PoMessage>,
    plural_rule: PluralRule,
}

struct PoMessage {
    msgctxt: Option<String>,
    msgid: String,
    msgid_plural: Option<String>,
    msgstr: Option<String>,
    plural_forms: BTreeMap<usize, String>,
}

#[derive(Default)]
struct EntryBuilder {
    msgctxt: Option<String>,
    msgid: Option<String>,
    msgid_plural: Option<String>,
    msgstr: Option<String>,
    plural_forms: BTreeMap<usize, String>,
    fuzzy: bool,
    obsolete: bool,
}

#[derive(Clone, Copy)]
enum Field {
    Msgctxt,
    Msgid,
    MsgidPlural,
    Msgstr,
    MsgstrPlural(usize),
}

fn parse_po(source: &str) -> Result<ParsedPo, String> {
    let mut messages = Vec::new();
    let mut plural_rule = PluralRule::default();
    let mut builder = EntryBuilder::default();
    let mut field: Option<Field> = None;
    let mut saw_header = false;

    for (line_no, raw_line) in source.lines().enumerate() {
        let line = raw_line.trim_start_matches('\u{feff}');
        let trimmed = line.trim();
        if trimmed.is_empty() {
            flush_entry(&mut builder, &mut messages, &mut plural_rule, &mut saw_header)?;
            field = None;
            continue;
        }
        if trimmed.starts_with("#~") {
            builder.obsolete = true;
            field = None;
            continue;
        }
        if trimmed.starts_with('#') {
            if let Some(flags) = trimmed.strip_prefix("#,") {
                if flags.split(',').any(|flag| flag.trim() == "fuzzy") {
                    builder.fuzzy = true;
                }
            }
            continue;
        }
        if trimmed.starts_with('"') {
            let Some(active) = field else {
                return Err(format!("line {}: string without a field", line_no + 1));
            };
            let piece = parse_quoted(trimmed)
                .map_err(|err| format!("line {}: {err}", line_no + 1))?;
            append_field(&mut builder, active, &piece);
            continue;
        }

        let keyword_end = line
            .find(|ch: char| ch.is_whitespace() || ch == '"')
            .unwrap_or(line.len());
        let keyword = &line[..keyword_end];
        let value = line[keyword_end..].trim();
        let next_field = if keyword == "msgctxt" {
            builder.msgctxt = Some(parse_value(value, line_no)?);
            Field::Msgctxt
        } else if keyword == "msgid" {
            builder.msgid = Some(parse_value(value, line_no)?);
            Field::Msgid
        } else if keyword == "msgid_plural" {
            builder.msgid_plural = Some(parse_value(value, line_no)?);
            Field::MsgidPlural
        } else if keyword == "msgstr" {
            builder.msgstr = Some(parse_value(value, line_no)?);
            Field::Msgstr
        } else if let Some(index) = keyword
            .strip_prefix("msgstr[")
            .and_then(|rest| rest.strip_suffix(']'))
            .and_then(|rest| rest.parse::<usize>().ok())
        {
            builder.plural_forms.insert(index, parse_value(value, line_no)?);
            Field::MsgstrPlural(index)
        } else {
            return Err(format!("line {}: unknown field {keyword:?}", line_no + 1));
        };
        field = Some(next_field);
    }
    flush_entry(&mut builder, &mut messages, &mut plural_rule, &mut saw_header)?;
    Ok(ParsedPo {
        messages,
        plural_rule,
    })
}

fn parse_value(value: &str, line_no: usize) -> Result<String, String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    parse_quoted(value).map_err(|err| format!("line {}: {err}", line_no + 1))
}

fn append_field(builder: &mut EntryBuilder, field: Field, piece: &str) {
    match field {
        Field::Msgctxt => {
            if let Some(value) = builder.msgctxt.as_mut() {
                value.push_str(piece);
            }
        }
        Field::Msgid => {
            if let Some(value) = builder.msgid.as_mut() {
                value.push_str(piece);
            }
        }
        Field::MsgidPlural => {
            if let Some(value) = builder.msgid_plural.as_mut() {
                value.push_str(piece);
            }
        }
        Field::Msgstr => {
            if let Some(value) = builder.msgstr.as_mut() {
                value.push_str(piece);
            }
        }
        Field::MsgstrPlural(index) => {
            builder.plural_forms.entry(index).or_default().push_str(piece);
        }
    }
}

fn flush_entry(
    builder: &mut EntryBuilder,
    messages: &mut Vec<PoMessage>,
    plural_rule: &mut PluralRule,
    saw_header: &mut bool,
) -> Result<(), String> {
    let Some(msgid) = builder.msgid.take() else {
        *builder = EntryBuilder::default();
        return Ok(());
    };
    let msgctxt = builder.msgctxt.take();
    let msgid_plural = builder.msgid_plural.take();
    let msgstr = builder.msgstr.take();
    let plural_forms = std::mem::take(&mut builder.plural_forms);
    let fuzzy = builder.fuzzy;
    let obsolete = builder.obsolete;
    *builder = EntryBuilder::default();

    if obsolete || fuzzy {
        return Ok(());
    }
    if msgid.is_empty() && msgctxt.is_none() {
        if !*saw_header {
            if let Some(header) = msgstr.as_deref() {
                *plural_rule = parse_header_plural(header)?;
            }
            *saw_header = true;
        }
        return Ok(());
    }
    messages.push(PoMessage {
        msgctxt,
        msgid,
        msgid_plural,
        msgstr,
        plural_forms,
    });
    Ok(())
}

fn parse_quoted(raw: &str) -> Result<String, String> {
    let raw = raw.trim();
    if !raw.starts_with('"') || !raw.ends_with('"') || raw.len() < 2 {
        return Err(format!("expected a quoted string, got {raw:?}"));
    }
    let body = &raw[1..raw.len() - 1];
    let mut out = String::with_capacity(body.len());
    let mut chars = body.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        let Some(escaped) = chars.next() else {
            return Err("unterminated escape sequence".to_string());
        };
        match escaped {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            'a' => out.push('\u{0007}'),
            'b' => out.push('\u{0008}'),
            'f' => out.push('\u{000c}'),
            'v' => out.push('\u{000b}'),
            '0'..='7' => {
                let mut value = escaped.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    let Some(next) = chars.clone().next() else { break };
                    let Some(digit) = next.to_digit(8) else { break };
                    chars.next();
                    value = value * 8 + digit;
                }
                if let Some(ch) = char::from_u32(value) {
                    out.push(ch);
                }
            }
            'x' => {
                let mut value = 0u32;
                let mut digits = 0;
                while digits < 2 {
                    let Some(next) = chars.clone().next() else { break };
                    let Some(digit) = next.to_digit(16) else { break };
                    chars.next();
                    value = value * 16 + digit;
                    digits += 1;
                }
                if let Some(ch) = char::from_u32(value) {
                    out.push(ch);
                }
            }
            other => out.push(other),
        }
    }
    Ok(out)
}

fn parse_header_plural(header: &str) -> Result<PluralRule, String> {
    let mut nplurals = 2usize;
    let mut expression = "n != 1".to_string();
    for line in header.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if !name.trim().eq_ignore_ascii_case("plural-forms") {
            continue;
        }
        for item in value.split(';') {
            let Some((key, val)) = item.split_once('=') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let val = val.trim();
            if key == "nplurals" {
                let parsed: usize = val
                    .parse()
                    .map_err(|_| format!("invalid nplurals in PO header: {val:?}"))?;
                if parsed == 0 {
                    return Err("PO header nplurals must be at least 1".to_string());
                }
                nplurals = parsed;
            } else if key == "plural" {
                expression = val.to_string();
            }
        }
    }
    let expr = Expr::parse(&expression)?;
    // Validate that the expression evaluates and divides safely for small n.
    for n in 0..100 {
        let _ = expr.eval(n)?;
    }
    Ok(PluralRule {
        nplurals,
        expr,
        source: expression,
    })
}

// ---------------------------------------------------------------------------
// Plural-Forms expression evaluator
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
struct PluralRule {
    nplurals: usize,
    expr: Expr,
    source: String,
}

impl Default for PluralRule {
    fn default() -> Self {
        Self {
            nplurals: 2,
            expr: Expr::parse("n != 1").expect("default plural expression"),
            source: "n != 1".to_string(),
        }
    }
}

impl PluralRule {
    fn index(&self, n: i64, forms: usize) -> usize {
        let raw = self.expr.eval(n).unwrap_or(if n == 1 { 0 } else { 1 });
        if raw < 0 {
            return 0;
        }
        let index = raw as usize;
        let limit = forms.min(self.nplurals).max(1);
        if index < limit {
            index
        } else {
            limit - 1
        }
    }
}

#[derive(Clone, Debug)]
enum Expr {
    Num(i64),
    N,
    Unary(UnaryOp, Box<Expr>),
    Binary(BinaryOp, Box<Expr>, Box<Expr>),
    Ternary(Box<Expr>, Box<Expr>, Box<Expr>),
}

#[derive(Clone, Copy, Debug)]
enum UnaryOp {
    Not,
    Neg,
    Pos,
}

#[derive(Clone, Copy, Debug)]
enum BinaryOp {
    Or,
    And,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Expr::Num(value) => write!(f, "{value}"),
            Expr::N => write!(f, "n"),
            Expr::Unary(op, inner) => {
                let symbol = match op {
                    UnaryOp::Not => "!",
                    UnaryOp::Neg => "-",
                    UnaryOp::Pos => "+",
                };
                write!(f, "{symbol}{inner}")
            }
            Expr::Binary(op, lhs, rhs) => {
                let symbol = match op {
                    BinaryOp::Or => "||",
                    BinaryOp::And => "&&",
                    BinaryOp::Eq => "==",
                    BinaryOp::Ne => "!=",
                    BinaryOp::Lt => "<",
                    BinaryOp::Le => "<=",
                    BinaryOp::Gt => ">",
                    BinaryOp::Ge => ">=",
                    BinaryOp::Add => "+",
                    BinaryOp::Sub => "-",
                    BinaryOp::Mul => "*",
                    BinaryOp::Div => "/",
                    BinaryOp::Mod => "%",
                };
                write!(f, "({lhs} {symbol} {rhs})")
            }
            Expr::Ternary(cond, yes, no) => write!(f, "({cond} ? {yes} : {no})"),
        }
    }
}

impl Expr {
    fn parse(source: &str) -> Result<Self, String> {
        let mut parser = ExprParser {
            bytes: source.as_bytes(),
            pos: 0,
        };
        let expr = parser
            .parse_ternary()
            .map_err(|err| format!("invalid Plural-Forms expression {source:?}: {err}"))?;
        parser.skip_ws();
        if parser.pos < parser.bytes.len() {
            return Err(format!(
                "invalid Plural-Forms expression {source:?}: unexpected trailing text"
            ));
        }
        Ok(expr)
    }

    fn eval(&self, n: i64) -> Result<i64, String> {
        let value = match self {
            Expr::Num(number) => *number,
            Expr::N => n,
            Expr::Unary(op, inner) => match op {
                UnaryOp::Not => i64::from(inner.eval(n)? == 0),
                UnaryOp::Neg => -inner.eval(n)?,
                UnaryOp::Pos => inner.eval(n)?,
            },
            Expr::Binary(op, lhs, rhs) => {
                let left = lhs.eval(n)?;
                let right = rhs.eval(n)?;
                match op {
                    BinaryOp::Or => i64::from(left != 0 || right != 0),
                    BinaryOp::And => i64::from(left != 0 && right != 0),
                    BinaryOp::Eq => i64::from(left == right),
                    BinaryOp::Ne => i64::from(left != right),
                    BinaryOp::Lt => i64::from(left < right),
                    BinaryOp::Le => i64::from(left <= right),
                    BinaryOp::Gt => i64::from(left > right),
                    BinaryOp::Ge => i64::from(left >= right),
                    BinaryOp::Add => left.wrapping_add(right),
                    BinaryOp::Sub => left.wrapping_sub(right),
                    BinaryOp::Mul => left.wrapping_mul(right),
                    BinaryOp::Div => {
                        if right == 0 {
                            return Err("division by zero".to_string());
                        }
                        left / right
                    }
                    BinaryOp::Mod => {
                        if right == 0 {
                            return Err("division by zero".to_string());
                        }
                        left % right
                    }
                }
            }
            Expr::Ternary(cond, yes, no) => {
                if cond.eval(n)? != 0 {
                    yes.eval(n)?
                } else {
                    no.eval(n)?
                }
            }
        };
        Ok(value)
    }
}

struct ExprParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> ExprParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn consume(&mut self, expected: &str) -> bool {
        self.skip_ws();
        let bytes = expected.as_bytes();
        if self.bytes[self.pos..].starts_with(bytes) {
            self.pos += bytes.len();
            true
        } else {
            false
        }
    }

    fn parse_ternary(&mut self) -> Result<Expr, String> {
        let cond = self.parse_or()?;
        if self.consume("?") {
            let yes = self.parse_ternary()?;
            if !self.consume(":") {
                return Err("expected ':' in conditional expression".to_string());
            }
            let no = self.parse_ternary()?;
            return Ok(Expr::Ternary(Box::new(cond), Box::new(yes), Box::new(no)));
        }
        Ok(cond)
    }

    fn parse_or(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_and()?;
        while self.consume("||") {
            let rhs = self.parse_and()?;
            lhs = Expr::Binary(BinaryOp::Or, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_and(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_equality()?;
        while self.consume("&&") {
            let rhs = self.parse_equality()?;
            lhs = Expr::Binary(BinaryOp::And, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_equality(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_relational()?;
        loop {
            let op = if self.consume("==") {
                BinaryOp::Eq
            } else if self.consume("!=") {
                BinaryOp::Ne
            } else {
                break;
            };
            let rhs = self.parse_relational()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_relational(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_additive()?;
        loop {
            let op = if self.consume("<=") {
                BinaryOp::Le
            } else if self.consume(">=") {
                BinaryOp::Ge
            } else if self.consume("<") {
                BinaryOp::Lt
            } else if self.consume(">") {
                BinaryOp::Gt
            } else {
                break;
            };
            let rhs = self.parse_additive()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_additive(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_multiplicative()?;
        loop {
            let op = if self.consume("+") {
                BinaryOp::Add
            } else if self.consume("-") {
                BinaryOp::Sub
            } else {
                break;
            };
            let rhs = self.parse_multiplicative()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_multiplicative(&mut self) -> Result<Expr, String> {
        let mut lhs = self.parse_unary()?;
        loop {
            let op = if self.consume("*") {
                BinaryOp::Mul
            } else if self.consume("/") {
                BinaryOp::Div
            } else if self.consume("%") {
                BinaryOp::Mod
            } else {
                break;
            };
            let rhs = self.parse_unary()?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        if self.consume("!") {
            return Ok(Expr::Unary(UnaryOp::Not, Box::new(self.parse_unary()?)));
        }
        if self.consume("-") {
            return Ok(Expr::Unary(UnaryOp::Neg, Box::new(self.parse_unary()?)));
        }
        if self.consume("+") {
            return Ok(Expr::Unary(UnaryOp::Pos, Box::new(self.parse_unary()?)));
        }
        self.parse_primary()
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        self.skip_ws();
        let Some(ch) = self.peek() else {
            return Err("unexpected end of expression".to_string());
        };
        if ch == b'(' {
            self.consume("(");
            let expr = self.parse_ternary()?;
            if !self.consume(")") {
                return Err("missing ')'".to_string());
            }
            return Ok(expr);
        }
        if ch.is_ascii_digit() {
            let start = self.pos;
            while self
                .bytes
                .get(self.pos)
                .is_some_and(|byte| byte.is_ascii_digit())
            {
                self.pos += 1;
            }
            let text = std::str::from_utf8(&self.bytes[start..self.pos])
                .map_err(|_| "invalid number".to_string())?;
            let number = text
                .parse::<i64>()
                .map_err(|_| format!("invalid number {text:?}"))?;
            return Ok(Expr::Num(number));
        }
        if ch == b'n' {
            let start = self.pos;
            while self
                .bytes
                .get(self.pos)
                .is_some_and(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            {
                self.pos += 1;
            }
            let word = std::str::from_utf8(&self.bytes[start..self.pos]).unwrap_or("");
            if word == "n" {
                return Ok(Expr::N);
            }
            return Err(format!("unknown identifier {word:?}"));
        }
        Err(format!("unexpected character {:?}", ch as char))
    }
}

// ---------------------------------------------------------------------------
// Locale selection and runtime state
// ---------------------------------------------------------------------------

struct Runtime {
    requested: String,
    catalog: Catalog,
}

impl Runtime {
    fn client_json(&self) -> String {
        self.catalog.client_json(&self.requested)
    }
}

static GLOBAL: OnceLock<RwLock<Arc<Runtime>>> = OnceLock::new();

fn global_cell() -> &'static RwLock<Arc<Runtime>> {
    GLOBAL.get_or_init(|| {
        let locale = DEFAULT_LOCALE.to_string();
        let source = embedded_source(DEFAULT_LOCALE).unwrap_or("");
        let catalog = Catalog::from_po(DEFAULT_LOCALE, source).unwrap_or_else(|err| {
            // The embedded English file is validated by tests. Keep the server
            // usable even if a local development tree is broken.
            tracing::error!(error = %err, "embedded English PO file failed to parse");
            Catalog::empty()
        });
        RwLock::new(Arc::new(Runtime { requested: locale, catalog }))
    })
}

fn embedded_source(locale: &str) -> Option<&'static str> {
    let wanted = locale.to_ascii_lowercase();
    EMBEDDED_LOCALES
        .iter()
        .find(|(id, _)| *id == wanted)
        .map(|(_, source)| *source)
}

fn set_runtime(requested: String, catalog: Catalog) {
    let runtime = Arc::new(Runtime { requested, catalog });
    let cell = global_cell();
    *cell.write().unwrap_or_else(|err| err.into_inner()) = runtime;
}

fn runtime() -> Arc<Runtime> {
    global_cell()
        .read()
        .unwrap_or_else(|err| err.into_inner())
        .clone()
}

pub fn locale() -> String {
    runtime().requested.clone()
}

pub fn text_direction() -> &'static str {
    let locale = locale().to_ascii_lowercase();
    let base = locale.split('-').next().unwrap_or("");
    if matches!(base, "ar" | "fa" | "he" | "ps" | "ur" | "yi") {
        "rtl"
    } else {
        "ltr"
    }
}

pub fn client_json() -> String {
    runtime().client_json()
}

pub fn tr(msgid: &str) -> String {
    runtime().catalog.translate(msgid)
}

pub fn trf(msgid: &str, args: &[(&str, String)]) -> String {
    let translated = tr(msgid);
    if args.is_empty() {
        translated
    } else {
        interpolate(&translated, args)
    }
}

    pub fn trn(key: &str, count: i64) -> String {
        let text = runtime().catalog.translate_plural(key, count);
        interpolate(&text, &[("count", count.to_string())])
    }

    pub fn trnf(key: &str, count: i64, args: &[(&str, String)]) -> String {
        let mut all = Vec::with_capacity(args.len() + 1);
        all.push(("count", count.to_string()));
        all.extend(args.iter().cloned());
        let text = runtime().catalog.translate_plural(key, count);
        interpolate(&text, &all)
    }

/// Load configuration from the environment and select the active catalog.
/// Call once at startup. A missing selected locale or a malformed selected PO
/// file is a startup error.
pub fn init_from_env() -> Result<(), String> {
    let dir = locales_dir();
    let selected_raw = std::env::var(LOCALE_ENV).unwrap_or_default();
    let selected = if selected_raw.trim().is_empty() {
        DEFAULT_LOCALE.to_string()
    } else {
        canonical_locale(&selected_raw)
            .ok_or_else(|| format!("invalid {LOCALE_ENV} value {selected_raw:?}"))?
    };
    let (requested, catalog) = load_selected(&selected, &dir)?;
    set_runtime(requested, catalog);
    tracing::info!(
        locale = %locale(),
        locales_dir = %dir.display(),
        "locale ready"
    );
    Ok(())
}

pub fn locales_dir() -> PathBuf {
    std::env::var(LOCALES_DIR_ENV)
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| crate::storage::data_dir().join("locales"))
}

/// Resolve `selected` against embedded and external PO files. External files
/// override embedded ones with the same locale.
fn load_selected(selected: &str, locales_dir: &Path) -> Result<(String, Catalog), String> {
    let mut sources: BTreeMap<String, (String, String)> = BTreeMap::new();
    for (id, source) in EMBEDDED_LOCALES {
        sources.insert(id.to_string(), (id.to_string(), (*source).to_string()));
    }
    if locales_dir.is_dir() {
        let entries = std::fs::read_dir(locales_dir).map_err(|err| {
            format!(
                "could not read locales directory {}: {err}",
                locales_dir.display()
            )
        })?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("po") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let Some(id) = canonical_locale(stem) else {
                tracing::warn!(path = %path.display(), "skipping PO file with invalid locale name");
                continue;
            };
            match std::fs::read_to_string(&path) {
                Ok(source) => {
                    sources.insert(id.clone(), (id, source));
                }
                Err(err) => {
                    tracing::warn!(path = %path.display(), error = %err, "skipping unreadable PO file");
                }
            }
        }
    }

    let wanted = selected.to_ascii_lowercase();
    let base = wanted.split('-').next().unwrap_or(&wanted).to_string();
    let resolved = if sources.contains_key(&wanted) {
        wanted.clone()
    } else if sources.contains_key(&base) {
        base.clone()
    } else {
        return Err(format!(
            "locale {selected:?} was not found. Add {selected}.po or leave {LOCALE_ENV} unset for English."
        ));
    };

    // Embedded catalogs other than the selected one must not stop startup.
    for (id, (_, source)) in &sources {
        if id != &resolved {
            if let Err(err) = Catalog::from_po(id, source) {
                tracing::warn!(locale = %id, error = %err, "ignoring malformed PO file");
            }
        }
    }

    let (catalog_id, source) = sources
        .get(&resolved)
        .ok_or_else(|| format!("locale {selected:?} was not found"))?;
    let mut catalog = Catalog::from_po(catalog_id, source)
        .map_err(|err| format!("could not load locale {catalog_id:?}: {err}"))?;
    let english = if catalog_id == DEFAULT_LOCALE {
        catalog.clone()
    } else {
        match sources.get(DEFAULT_LOCALE) {
            Some((id, source)) => match Catalog::from_po(id, source) {
                Ok(english) => english,
                Err(err) => {
                    tracing::warn!(locale = %DEFAULT_LOCALE, error = %err, "ignoring malformed English PO file");
                    embedded_source(DEFAULT_LOCALE)
                        .and_then(|source| Catalog::from_po(DEFAULT_LOCALE, source).ok())
                        .unwrap_or_else(Catalog::empty)
                }
            },
            None => embedded_source(DEFAULT_LOCALE)
                .and_then(|source| Catalog::from_po(DEFAULT_LOCALE, source).ok())
                .unwrap_or_else(Catalog::empty),
        }
    };
    catalog.set_fallback(english);
    Ok((selected.to_string(), catalog))
}

fn canonical_locale(raw: &str) -> Option<String> {
    let normalized = raw.trim().replace('_', "-");
    if normalized.is_empty() {
        return None;
    }
    let parts: Vec<&str> = normalized.split('-').collect();
    if parts.iter().any(|part| {
        part.is_empty()
            || !part
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric())
    }) {
        return None;
    }
    let mut out = Vec::with_capacity(parts.len());
    for (index, part) in parts.iter().enumerate() {
        let mut chars = part.chars();
        let Some(first) = chars.next() else {
            return None;
        };
        let converted = if index == 0 {
            format!("{}{}", first.to_ascii_lowercase(), chars.as_str().to_ascii_lowercase())
        } else if part.len() == 2 && part.chars().all(|ch| ch.is_ascii_alphabetic()) {
            part.to_ascii_uppercase()
        } else if part.len() == 4 && part.chars().all(|ch| ch.is_ascii_alphabetic()) {
            format!("{}{}", first.to_ascii_uppercase(), chars.as_str().to_ascii_lowercase())
        } else {
            part.to_ascii_lowercase()
        };
        out.push(converted);
    }
    Some(out.join("-"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ENGLISH: &str = r#"
msgid ""
msgstr ""
"Language: en\n"
"Plural-Forms: nplurals=2; plural=(n != 1);\n"

msgid "test.fuzzy"
msgstr "Fuzzy"

msgid "test.save"
msgstr "Save"

msgid "test.hello"
msgstr "Hello {name}"

msgid "test.entry"
msgid_plural "test.entry_plural"
msgstr[0] "{count} entry"
msgstr[1] "{count} entries"

msgctxt "button"
msgid "test.close"
msgstr "Close"

msgid "test.empty"
msgstr "Only in English"

msgid "test.only_fallback"
msgstr "English fallback"
"#;

    const FRENCH: &str = r#"
msgid ""
msgstr ""
"Language: fr\n"
"Content-Type: text/plain; charset=UTF-8\n"
"Plural-Forms: nplurals=2; plural=(n > 1);\n"

#, fuzzy
msgid "test.fuzzy"
msgstr "Flou"

msgid "test.save"
msgstr "Enregistrer"

msgid "test.hello"
msgstr "Bonjour {name}"

msgid "test.entry"
msgid_plural "test.entry_plural"
msgstr[0] "{count} entrée"
msgstr[1] "{count} entrées"

msgctxt "button"
msgid "test.close"
msgstr "Fermer"

msgid "test.empty"
msgstr ""
"#;

    const SLAVIC: &str = r#"
msgid ""
msgstr ""
"Plural-Forms: nplurals=3; plural=(n%10==1 && n%100!=11 ? 0 : n%10>=2 && n%10<=4 && (n%100<12 || n%100>14) ? 1 : 2);\n"

msgid "test.day"
msgid_plural "test.day_plural"
msgstr[0] "{count} день"
msgstr[1] "{count} дня"
msgstr[2] "{count} дней"
"#;

    fn with_english_fallback(mut catalog: Catalog) -> Catalog {
        catalog.set_fallback(Catalog::from_po("en", ENGLISH).unwrap());
        catalog
    }

    #[test]
    fn translates_and_falls_back_to_english() {
        let catalog = with_english_fallback(Catalog::from_po("fr", FRENCH).unwrap());
        assert_eq!(catalog.translate("test.save"), "Enregistrer");
        assert_eq!(catalog.translate("test.empty"), "Only in English");
        assert_eq!(catalog.translate("test.only_fallback"), "English fallback");
        assert_eq!(catalog.translate("test.missing"), "test.missing");
        // Fuzzy entries are ignored so unfinished translations never ship.
        assert_eq!(catalog.translate("test.fuzzy"), "Fuzzy");
        assert_eq!(catalog.translate_ctx(Some("button"), "test.close"), "Fermer");
    }

    #[test]
    fn plural_rules_select_forms() {
        let french = with_english_fallback(Catalog::from_po("fr", FRENCH).unwrap());
        assert_eq!(french.translate_plural("test.entry", 0), "{count} entrée");
        assert_eq!(french.translate_plural("test.entry", 1), "{count} entrée");
        assert_eq!(french.translate_plural("test.entry", 2), "{count} entrées");

        let russian = with_english_fallback(Catalog::from_po("ru", SLAVIC).unwrap());
        assert_eq!(russian.translate_plural("test.day", 1), "{count} день");
        assert_eq!(russian.translate_plural("test.day", 2), "{count} дня");
        assert_eq!(russian.translate_plural("test.day", 5), "{count} дней");
        assert_eq!(russian.translate_plural("test.day", 11), "{count} дней");
        assert_eq!(russian.translate_plural("test.day", 21), "{count} день");
        // Missing plural entries use the English rule (21 is plural in English).
        assert_eq!(russian.translate_plural("test.entry", 21), "{count} entries");
    }

    #[test]
    fn interpolates_named_placeholders() {
        let catalog = Catalog::from_po("fr", FRENCH).unwrap();
        let text = catalog.translate("test.hello");
        assert_eq!(interpolate(&text, &[("name", "Maya".to_string())]), "Bonjour Maya");
        assert_eq!(interpolate("Hi {name}", &[]), "Hi {name}");
    }

    #[test]
    fn resolves_external_locales_and_base_language() {
        let dir = std::env::temp_dir().join(format!(
            "openberry-locales-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fr.po"), FRENCH).unwrap();
        let (requested, catalog) = load_selected("fr-CA", &dir).unwrap();
        assert_eq!(requested, "fr-CA");
        assert_eq!(catalog.translate("test.save"), "Enregistrer");
        assert_eq!(catalog.translate("settings.save"), "Save");
        assert!(catalog.client_json("fr-CA").contains("test.save"));
        let err = load_selected("de", &dir).unwrap_err();
        assert!(err.contains("not found"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_selected_catalog_is_an_error() {
        let dir = std::env::temp_dir().join(format!(
            "openberry-locales-bad-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fr.po"), "msgid \"Broken\ngarbage").unwrap();
        let err = load_selected("fr", &dir).unwrap_err();
        assert!(err.contains("could not load locale"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn embedded_english_catalog_parses() {
        let source = embedded_source(DEFAULT_LOCALE).expect("locales/en.po is embedded");
        let catalog = Catalog::from_po(DEFAULT_LOCALE, source).expect("en.po parses");
        assert_eq!(catalog.translate("settings.save"), "Save");
        assert!(catalog.client_json("en").contains("settings.save"));
    }
}
