// SPDX-License-Identifier: MIT OR Apache-2.0
//! Recursive-descent parser over the tokens from [`super::lexer`].
//!
//! Every construct function returns `Result<_, String>`: an `Err` carries a short reason, and the
//! caller records it as a [`Diagnostic`], skips to a safe point and goes on. Nothing here fails
//! the whole parse.

use super::ParseOptions;
use super::lexer::{TokKind, Token};
use super::model::{
    Alias, BaseType, Coclass, CoclassInterface, Constant, Diagnostic, Enum, EnumValue, Interface,
    InterfaceKind, Library, Member, MemberFlags, MemberKind, Module, Param, ParamDirection,
    ParsedIdl, Record, RecordKind, TypeDef, TypeFlags, TypeRef,
};

/// The `IUnknown` and `IDispatch` members a `dispinterface` repeats as `restricted` plumbing.
const PLUMBING: [&str; 7] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "GetTypeInfoCount",
    "GetTypeInfo",
    "GetIDsOfNames",
    "Invoke",
];

/// Calling-convention keywords that may sit between a member's return type and its name.
const CALLING_CONVENTIONS: [&str; 12] = [
    "_stdcall",
    "__stdcall",
    "stdcall",
    "_cdecl",
    "__cdecl",
    "cdecl",
    "_pascal",
    "__pascal",
    "pascal",
    "_fastcall",
    "__fastcall",
    "WINAPI",
];

/// Words that combine with the next word into one base type (`unsigned long`).
const SIGN_WORDS: [&str; 2] = ["unsigned", "signed"];
const SIGNABLE: [&str; 10] =
    ["char", "short", "int", "long", "hyper", "small", "__int8", "__int16", "__int32", "__int64"];

type Parsed<T> = Result<T, String>;

/// One attribute from a `[...]` list.
#[derive(Debug)]
struct Attr {
    name: String,
    /// The text between the parentheses, trimmed; `None` without parentheses.
    raw: Option<String>,
    /// The first string literal between the parentheses.
    string: Option<String>,
}

#[derive(Debug, Default)]
struct Attrs(Vec<Attr>);

impl Attrs {
    fn has(&self, name: &str) -> bool {
        self.0.iter().any(|a| a.name == name)
    }

    fn raw(&self, name: &str) -> Option<String> {
        self.0.iter().find(|a| a.name == name).and_then(|a| a.raw.clone())
    }

    fn string(&self, name: &str) -> Option<String> {
        self.0.iter().find(|a| a.name == name).and_then(|a| a.string.clone())
    }

    fn type_flags(&self) -> TypeFlags {
        TypeFlags {
            dual: self.has("dual"),
            oleautomation: self.has("oleautomation"),
            hidden: self.has("hidden"),
            restricted: self.has("restricted"),
            nonextensible: self.has("nonextensible"),
            noncreatable: self.has("noncreatable"),
        }
    }

    fn extend(&mut self, other: Self) {
        self.0.extend(other.0);
    }
}

pub(crate) struct Parser<'a> {
    src: &'a str,
    toks: Vec<Token>,
    pos: usize,
    diags: Vec<Diagnostic>,
    options: ParseOptions,
}

impl<'a> Parser<'a> {
    pub(crate) fn new(
        src: &'a str,
        toks: Vec<Token>,
        diags: Vec<Diagnostic>,
        options: ParseOptions,
    ) -> Self {
        Self { src, toks, pos: 0, diags, options }
    }

    // ----- token helpers -------------------------------------------------------------------

    fn peek(&self) -> Option<&Token> {
        self.toks.get(self.pos)
    }

    fn peek_at(&self, offset: usize) -> Option<&Token> {
        self.toks.get(self.pos.saturating_add(offset))
    }

    fn text(&self, tok: &Token) -> &'a str {
        self.src.get(tok.start..tok.end).unwrap_or("")
    }

    fn bump(&mut self) {
        self.pos = self.pos.saturating_add(1);
    }

    fn at_end(&self) -> bool {
        self.pos >= self.toks.len()
    }

    fn line(&self) -> u32 {
        self.peek().or_else(|| self.toks.last()).map_or(1, |t| t.line)
    }

    fn is_punct_at(&self, offset: usize, c: char) -> bool {
        matches!(self.peek_at(offset), Some(t) if t.kind == TokKind::Punct(c))
    }

    fn is_punct(&self, c: char) -> bool {
        self.is_punct_at(0, c)
    }

    fn ident_at(&self, offset: usize) -> Option<&'a str> {
        match self.peek_at(offset) {
            Some(t) if t.kind == TokKind::Ident => Some(self.text(t)),
            _ => None,
        }
    }

    fn ident(&self) -> Option<&'a str> {
        self.ident_at(0)
    }

    fn is_ident(&self, word: &str) -> bool {
        self.ident() == Some(word)
    }

    fn describe_next(&self) -> String {
        match self.peek() {
            None => "end of input".to_owned(),
            Some(t) => match &t.kind {
                TokKind::Str(_) => "a string".to_owned(),
                _ => format!("'{}'", self.text(t)),
            },
        }
    }

    fn expect_punct(&mut self, c: char) -> Parsed<()> {
        if self.is_punct(c) {
            self.bump();
            Ok(())
        } else {
            Err(format!("expected '{c}', found {}", self.describe_next()))
        }
    }

    fn expect_ident(&mut self, what: &str) -> Parsed<String> {
        match self.ident() {
            Some(word) => {
                self.bump();
                Ok(word.to_owned())
            }
            None => Err(format!("expected {what}, found {}", self.describe_next())),
        }
    }

    /// Consumes a `;` if one follows.
    fn eat_semicolon(&mut self) {
        if self.is_punct(';') {
            self.bump();
        }
    }

    fn diag(&mut self, line: u32, message: String) {
        self.diags.push(Diagnostic { line, message });
    }

    /// Skips one statement: up to and including a `;` at nesting depth 0, or a balanced `{...}`
    /// block and the `;` after it. Stops before a `}` at depth 0 (the end of the enclosing block).
    /// Consumes at least one token unless at the end of input or at such a `}`.
    fn skip_statement(&mut self) {
        let mut depth: usize = 0;
        while let Some(tok) = self.peek() {
            match tok.kind {
                TokKind::Punct('{' | '(' | '[') => depth = depth.saturating_add(1),
                TokKind::Punct('}') if depth == 0 => return,
                TokKind::Punct('}') => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        self.bump();
                        self.eat_semicolon();
                        return;
                    }
                }
                TokKind::Punct(')' | ']') => depth = depth.saturating_sub(1),
                TokKind::Punct(';') if depth == 0 => {
                    self.bump();
                    return;
                }
                _ => {}
            }
            self.bump();
        }
    }

    /// Skips a balanced group that starts at the current opening token.
    fn skip_group(&mut self, open: char, close: char) -> Parsed<()> {
        self.expect_punct(open)?;
        let mut depth: usize = 1;
        while let Some(tok) = self.peek() {
            if tok.kind == TokKind::Punct(open) {
                depth = depth.saturating_add(1);
            } else if tok.kind == TokKind::Punct(close) {
                depth = depth.saturating_sub(1);
            }
            self.bump();
            if depth == 0 {
                return Ok(());
            }
        }
        Err(format!("'{open}' not closed before the end of input"))
    }

    // ----- attributes and types ------------------------------------------------------------

    /// Parses an optional `[...]` attribute list.
    fn parse_attrs(&mut self) -> Parsed<Attrs> {
        let mut attrs = Attrs::default();
        if !self.is_punct('[') {
            return Ok(attrs);
        }
        self.bump();
        loop {
            let Some(tok) = self.peek() else {
                return Err("attribute list not closed before the end of input".to_owned());
            };
            match tok.kind {
                TokKind::Punct(']') => {
                    self.bump();
                    return Ok(attrs);
                }
                TokKind::Punct(',') => self.bump(),
                TokKind::Ident | TokKind::Number => {
                    let name = self.text(tok).to_owned();
                    self.bump();
                    let (raw, string) =
                        if self.is_punct('(') { self.parse_attr_arg()? } else { (None, None) };
                    attrs.0.push(Attr { name, raw, string });
                }
                _ => return Err(format!("unexpected {} in attribute list", self.describe_next())),
            }
        }
    }

    /// Parses `( ... )` after an attribute name; returns the raw text and the first string.
    fn parse_attr_arg(&mut self) -> Parsed<(Option<String>, Option<String>)> {
        let open_end = self.peek().map_or(0, |t| t.end);
        self.bump();
        let mut depth: usize = 1;
        let mut string = None;
        while let Some(tok) = self.peek() {
            match &tok.kind {
                TokKind::Punct('(') => depth = depth.saturating_add(1),
                TokKind::Punct(')') => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        let raw = self.src.get(open_end..tok.start).unwrap_or("").trim().to_owned();
                        self.bump();
                        return Ok((Some(raw), string));
                    }
                }
                TokKind::Str(s) if string.is_none() => string = Some(s.clone()),
                _ => {}
            }
            self.bump();
        }
        Err("attribute argument not closed before the end of input".to_owned())
    }

    /// Parses a type: optional `const`, a base type, then `*`s.
    fn parse_type(&mut self) -> Parsed<TypeRef> {
        if self.is_ident("const") {
            self.bump();
        }
        let first = self.expect_ident("a type")?;
        let base = if first == "SAFEARRAY" && self.is_punct('(') {
            self.bump();
            let element = self.parse_type()?;
            self.expect_punct(')')?;
            BaseType::SafeArray(Box::new(element))
        } else if SIGN_WORDS.contains(&first.as_str())
            && self.ident().is_some_and(|w| SIGNABLE.contains(&w))
        {
            let second = self.expect_ident("a type")?;
            BaseType::Named(format!("{first} {second}"))
        } else if matches!(first.as_str(), "struct" | "union" | "enum") {
            let second = self.expect_ident("a type name")?;
            BaseType::Named(format!("{first} {second}"))
        } else {
            BaseType::Named(first)
        };
        let mut pointer_depth: u32 = 0;
        loop {
            if self.is_punct('*') {
                pointer_depth = pointer_depth.saturating_add(1);
                self.bump();
            } else if self.is_ident("const") {
                self.bump();
            } else {
                break;
            }
        }
        Ok(TypeRef { base, pointer_depth })
    }

    /// Skips an optional array suffix such as `[4]` after a declarator name.
    fn skip_array_suffix(&mut self) -> Parsed<()> {
        while self.is_punct('[') {
            self.skip_group('[', ']')?;
        }
        Ok(())
    }

    // ----- file and library ----------------------------------------------------------------

    pub(crate) fn parse_file(mut self) -> ParsedIdl {
        let mut libraries = Vec::new();
        while !self.at_end() {
            let start = self.pos;
            let line = self.line();
            let attrs = match self.parse_attrs() {
                Ok(attrs) => attrs,
                Err(reason) => {
                    self.diag(line, format!("{reason}; skipped"));
                    self.recover_top_level(start);
                    continue;
                }
            };
            if self.is_ident("library") {
                match self.parse_library(&attrs) {
                    Ok(library) => libraries.push(library),
                    Err(reason) => {
                        self.diag(line, format!("{reason}; library skipped"));
                        self.recover_top_level(start);
                    }
                }
            } else {
                let what = self.describe_next();
                self.diag(line, format!("{what} outside a library block; skipped"));
                self.recover_top_level(start);
            }
        }
        ParsedIdl { libraries, diagnostics: self.diags }
    }

    /// Skips a statement at the top level, consuming a stray `}` so the loop always advances.
    fn recover_top_level(&mut self, start: usize) {
        self.pos = start;
        self.skip_statement();
        if self.pos == start {
            self.bump();
        }
    }

    fn parse_library(&mut self, attrs: &Attrs) -> Parsed<Library> {
        self.bump(); // `library`
        let name = self.expect_ident("a library name")?;
        self.expect_punct('{')?;
        let mut library = Library {
            name,
            uuid: attrs.raw("uuid"),
            version: attrs.raw("version"),
            help_string: attrs.string("helpstring"),
            imports: Vec::new(),
            types: Vec::new(),
        };
        loop {
            if self.at_end() {
                let line = self.line();
                self.diag(line, format!("library '{}' not closed", library.name));
                break;
            }
            if self.is_punct('}') {
                self.bump();
                self.eat_semicolon();
                break;
            }
            self.parse_library_item(&mut library);
        }
        Ok(library)
    }

    fn parse_library_item(&mut self, library: &mut Library) {
        let line = self.line();
        let start = self.pos;
        let attrs = match self.parse_attrs() {
            Ok(attrs) => attrs,
            Err(reason) => {
                self.diag(line, format!("{reason}; skipped"));
                self.pos = start;
                self.skip_statement();
                if self.pos == start && !self.is_punct('}') {
                    self.bump();
                }
                return;
            }
        };
        let keyword_pos = self.pos;
        let item = match self.ident() {
            Some("importlib") => self.parse_importlib().map(|import| {
                library.imports.push(import);
                None
            }),
            Some("interface") => self.parse_interface(&attrs, InterfaceKind::Interface),
            Some("dispinterface") => self.parse_interface(&attrs, InterfaceKind::Dispinterface),
            Some("coclass") => self.parse_coclass(&attrs),
            Some("typedef") => self.parse_typedef(attrs).map(Some),
            Some("enum" | "struct" | "union") => self.parse_tagged(&attrs).map(Some),
            Some("module") => self.parse_module(&attrs).map(Some),
            Some(other) => Err(format!("unknown library item '{other}'")),
            None => Err(format!("unexpected {} in library", self.describe_next())),
        };
        match item {
            Ok(Some(ty)) => library.types.push(ty),
            Ok(None) => {}
            Err(reason) => {
                self.diag(line, format!("{reason}; skipped"));
                self.pos = keyword_pos;
                self.skip_statement();
            }
        }
        if self.pos == start && !self.is_punct('}') {
            self.bump();
        }
    }

    fn parse_importlib(&mut self) -> Parsed<String> {
        self.bump(); // `importlib`
        self.expect_punct('(')?;
        let name = match self.peek().map(|t| &t.kind) {
            Some(TokKind::Str(s)) => s.clone(),
            _ => return Err(format!("expected a string, found {}", self.describe_next())),
        };
        self.bump();
        self.expect_punct(')')?;
        self.eat_semicolon();
        Ok(name)
    }

    // ----- interfaces ----------------------------------------------------------------------

    fn parse_interface(&mut self, attrs: &Attrs, kind: InterfaceKind) -> Parsed<Option<TypeDef>> {
        self.bump(); // `interface` / `dispinterface`
        let name = self.expect_ident("an interface name")?;
        if self.is_punct(';') {
            self.bump();
            return Ok(None); // forward declaration
        }
        let mut base = None;
        if self.is_punct(':') {
            self.bump();
            base = Some(self.expect_ident("a base interface")?);
        }
        self.expect_punct('{')?;
        let mut interface = Interface {
            name,
            kind,
            uuid: attrs.raw("uuid"),
            base,
            help_string: attrs.string("helpstring"),
            flags: attrs.type_flags(),
            members: Vec::new(),
        };
        let mut in_properties = false;
        loop {
            if self.at_end() {
                return Err(format!("interface '{}' not closed", interface.name));
            }
            if self.is_punct('}') {
                self.bump();
                self.eat_semicolon();
                return Ok(Some(TypeDef::Interface(interface)));
            }
            if kind == InterfaceKind::Dispinterface && self.is_punct_at(1, ':') {
                match self.ident() {
                    Some("properties") => {
                        in_properties = true;
                        self.bump();
                        self.bump();
                        continue;
                    }
                    Some("methods") => {
                        in_properties = false;
                        self.bump();
                        self.bump();
                        continue;
                    }
                    _ => {}
                }
            }
            if kind == InterfaceKind::Dispinterface && self.is_ident("interface") {
                // `dispinterface X { interface Y; };`: X exposes Y's members late-bound.
                let line = self.line();
                self.bump();
                match self.expect_ident("an interface name") {
                    Ok(name) => {
                        interface.base = Some(name);
                        self.eat_semicolon();
                    }
                    Err(reason) => {
                        self.diag(line, format!("{reason}; skipped"));
                        self.skip_statement();
                    }
                }
                continue;
            }
            let line = self.line();
            let start = self.pos;
            match self.parse_member(kind, in_properties) {
                Ok(member) => {
                    if self.options.keep_plumbing || !is_plumbing(&member) {
                        interface.members.push(member);
                    }
                }
                Err(reason) => {
                    self.diag(line, format!("{reason} in '{}'; member skipped", interface.name));
                    self.pos = start;
                    self.skip_statement();
                }
            }
        }
    }

    /// Parses one member: `[attrs] Type [callconv] Name(params);` or, in the `properties:`
    /// section of a dispinterface, `[attrs] Type Name;`.
    fn parse_member(&mut self, kind: InterfaceKind, property: bool) -> Parsed<Member> {
        let attrs = self.parse_attrs()?;
        let declared_return = self.parse_type()?;
        if self.ident().is_some_and(|w| CALLING_CONVENTIONS.contains(&w)) {
            self.bump();
        }
        let name = self.expect_ident("a member name")?;
        let dispid = match attrs.raw("id") {
            None => None,
            Some(raw) => Some(
                parse_dispid(&raw).ok_or_else(|| format!("dispatch id '{raw}' not understood"))?,
            ),
        };
        let flags = MemberFlags {
            restricted: attrs.has("restricted"),
            hidden: attrs.has("hidden"),
            vararg: attrs.has("vararg"),
        };
        let help_string = attrs.string("helpstring");

        if property {
            self.skip_array_suffix()?;
            self.expect_punct(';')?;
            return Ok(Member {
                name,
                dispid,
                kind: MemberKind::Property,
                return_type: declared_return,
                params: Vec::new(),
                returns_hresult: false,
                help_string,
                flags,
            });
        }

        let raw_params = self.parse_params()?;
        self.expect_punct(';')?;

        let member_kind = if attrs.has("propget") {
            MemberKind::PropGet
        } else if attrs.has("propputref") {
            MemberKind::PropPutRef
        } else if attrs.has("propput") {
            MemberKind::PropPut
        } else {
            MemberKind::Method
        };

        let hresult =
            kind == InterfaceKind::Interface && declared_return == TypeRef::named("HRESULT");
        let mut logical_return = None;
        let mut params = Vec::with_capacity(raw_params.len());
        for raw in raw_params {
            if raw.lcid {
                continue;
            }
            if hresult && raw.retval && logical_return.is_none() {
                logical_return = Some(raw.param.ty.pointee());
                continue;
            }
            params.push(raw.param);
        }
        let return_type =
            if hresult { logical_return.unwrap_or_else(TypeRef::void) } else { declared_return };
        Ok(Member {
            name,
            dispid,
            kind: member_kind,
            return_type,
            params,
            returns_hresult: hresult,
            help_string,
            flags,
        })
    }

    fn parse_params(&mut self) -> Parsed<Vec<RawParam>> {
        self.expect_punct('(')?;
        let mut params = Vec::new();
        if self.is_punct(')') {
            self.bump();
            return Ok(params);
        }
        if self.is_ident("void") && self.is_punct_at(1, ')') {
            self.bump();
            self.bump();
            return Ok(params);
        }
        loop {
            let attrs = self.parse_attrs()?;
            let ty = self.parse_type()?;
            let name = match self.ident() {
                Some(word) => {
                    self.bump();
                    word.to_owned()
                }
                None => String::new(),
            };
            self.skip_array_suffix()?;
            let input = attrs.has("in");
            let output = attrs.has("out");
            let direction = match (input, output) {
                (true, true) => ParamDirection::InOut,
                (false, true) => ParamDirection::Out,
                _ => ParamDirection::In,
            };
            let default_value = attrs.raw("defaultvalue");
            params.push(RawParam {
                param: Param {
                    name,
                    ty,
                    direction,
                    optional: attrs.has("optional") || default_value.is_some(),
                    default_value,
                },
                retval: attrs.has("retval"),
                lcid: attrs.has("lcid"),
            });
            if self.is_punct(',') {
                self.bump();
                continue;
            }
            self.expect_punct(')')?;
            return Ok(params);
        }
    }

    // ----- coclass, typedef, enum, module --------------------------------------------------

    fn parse_coclass(&mut self, attrs: &Attrs) -> Parsed<Option<TypeDef>> {
        self.bump(); // `coclass`
        let name = self.expect_ident("a coclass name")?;
        if self.is_punct(';') {
            self.bump();
            return Ok(None); // forward declaration
        }
        self.expect_punct('{')?;
        let mut coclass = Coclass {
            name,
            uuid: attrs.raw("uuid"),
            help_string: attrs.string("helpstring"),
            flags: attrs.type_flags(),
            interfaces: Vec::new(),
        };
        loop {
            if self.at_end() {
                return Err(format!("coclass '{}' not closed", coclass.name));
            }
            if self.is_punct('}') {
                self.bump();
                self.eat_semicolon();
                return Ok(Some(TypeDef::Coclass(coclass)));
            }
            let line = self.line();
            let start = self.pos;
            match self.parse_coclass_entry() {
                Ok(entry) => coclass.interfaces.push(entry),
                Err(reason) => {
                    self.diag(line, format!("{reason} in coclass '{}'; skipped", coclass.name));
                    self.pos = start;
                    self.skip_statement();
                }
            }
        }
    }

    fn parse_coclass_entry(&mut self) -> Parsed<CoclassInterface> {
        let attrs = self.parse_attrs()?;
        let is_dispinterface = match self.ident() {
            Some("interface") => false,
            Some("dispinterface") => true,
            _ => {
                return Err(format!(
                    "expected 'interface' or 'dispinterface', found {}",
                    self.describe_next()
                ));
            }
        };
        self.bump();
        let name = self.expect_ident("an interface name")?;
        self.expect_punct(';')?;
        Ok(CoclassInterface {
            name,
            is_dispinterface,
            default: attrs.has("default"),
            source: attrs.has("source"),
            restricted: attrs.has("restricted"),
        })
    }

    fn parse_typedef(&mut self, outer: Attrs) -> Parsed<TypeDef> {
        self.bump(); // `typedef`
        let mut attrs = self.parse_attrs()?;
        attrs.extend(outer);
        match self.ident() {
            Some("enum") if self.is_punct_at(1, '{') || self.is_punct_at(2, '{') => {
                self.bump();
                let tag = self.optional_tag();
                let values = self.parse_enum_body()?;
                let name = self.typedef_name(tag)?;
                Ok(TypeDef::Enum(Enum {
                    name,
                    uuid: attrs.raw("uuid"),
                    help_string: attrs.string("helpstring"),
                    values,
                }))
            }
            Some(word @ ("struct" | "union"))
                if self.is_punct_at(1, '{') || self.is_punct_at(2, '{') =>
            {
                let kind = if word == "struct" { RecordKind::Struct } else { RecordKind::Union };
                self.bump();
                let tag = self.optional_tag();
                self.skip_group('{', '}')?;
                let name = self.typedef_name(tag)?;
                Ok(TypeDef::Record(Record { name, kind, help_string: attrs.string("helpstring") }))
            }
            _ => {
                let target = self.parse_type()?;
                let name = self.expect_ident("a typedef name")?;
                self.skip_array_suffix()?;
                self.expect_punct(';')?;
                Ok(TypeDef::Alias(Alias { name, target, help_string: attrs.string("helpstring") }))
            }
        }
    }

    /// `enum X { ... };`, `struct X { ... };` or `union X { ... };` without `typedef`.
    fn parse_tagged(&mut self, attrs: &Attrs) -> Parsed<TypeDef> {
        let word = self.ident().unwrap_or("");
        let is_enum = word == "enum";
        let kind = if word == "union" { RecordKind::Union } else { RecordKind::Struct };
        self.bump();
        let name = self.expect_ident("a type name")?;
        let help_string = attrs.string("helpstring");
        let ty = if is_enum {
            let values = self.parse_enum_body()?;
            TypeDef::Enum(Enum { name, uuid: attrs.raw("uuid"), help_string, values })
        } else {
            self.skip_group('{', '}')?;
            TypeDef::Record(Record { name, kind, help_string })
        };
        self.expect_punct(';')?;
        Ok(ty)
    }

    fn optional_tag(&mut self) -> Option<String> {
        let tag = self.ident().map(str::to_owned);
        if tag.is_some() {
            self.bump();
        }
        tag
    }

    /// Reads the name after a `typedef` body and the `;`; falls back to the tag.
    fn typedef_name(&mut self, tag: Option<String>) -> Parsed<String> {
        let name = match (self.ident(), tag) {
            (Some(word), _) => {
                self.bump();
                // `} Name, *PName;` declares pointer aliases too: skip them.
                while self.is_punct(',') {
                    self.bump();
                    while self.is_punct('*') {
                        self.bump();
                    }
                    self.expect_ident("a typedef name")?;
                }
                word.to_owned()
            }
            (None, Some(tag)) => tag,
            (None, None) => {
                return Err(format!("expected a typedef name, found {}", self.describe_next()));
            }
        };
        self.expect_punct(';')?;
        Ok(name)
    }

    fn parse_enum_body(&mut self) -> Parsed<Vec<EnumValue>> {
        self.expect_punct('{')?;
        let mut values: Vec<EnumValue> = Vec::new();
        let mut next: Option<i64> = Some(0);
        loop {
            if self.is_punct('}') {
                self.bump();
                return Ok(values);
            }
            if self.at_end() {
                return Err("enum not closed before the end of input".to_owned());
            }
            let line = self.line();
            let attrs = self.parse_attrs()?;
            let name = self.expect_ident("an enum constant")?;
            let value = if self.is_punct('=') {
                self.bump();
                let expr_start = self.pos;
                let mut depth: usize = 0;
                while let Some(tok) = self.peek() {
                    match tok.kind {
                        TokKind::Punct('(') => depth = depth.saturating_add(1),
                        TokKind::Punct(')') => depth = depth.saturating_sub(1),
                        TokKind::Punct(',' | '}') if depth == 0 => break,
                        _ => {}
                    }
                    self.bump();
                }
                let expr = self.toks.get(expr_start..self.pos).unwrap_or(&[]);
                let value = self.eval_enum_expr(expr, &values);
                if value.is_none() {
                    let text = self.span_text(expr);
                    self.diag(
                        line,
                        format!("enum value '{text}' of '{name}' not understood; skipped"),
                    );
                }
                value
            } else {
                let value = next;
                if value.is_none() {
                    self.diag(
                        line,
                        format!("enum constant '{name}' follows an unknown value; skipped"),
                    );
                }
                value
            };
            if let Some(value) = value {
                values.push(EnumValue { name, value, help_string: attrs.string("helpstring") });
            }
            next = value.and_then(|v| v.checked_add(1));
            if self.is_punct(',') {
                self.bump();
            }
        }
    }

    fn span_text(&self, toks: &[Token]) -> &'a str {
        match (toks.first(), toks.last()) {
            (Some(first), Some(last)) => self.src.get(first.start..last.end).unwrap_or(""),
            _ => "",
        }
    }

    /// Evaluates an enum initializer: a number, an earlier constant, unary minus, parentheses.
    fn eval_enum_expr(&self, toks: &[Token], values: &[EnumValue]) -> Option<i64> {
        match toks {
            [] => None,
            [single] => match single.kind {
                TokKind::Number => parse_int(self.text(single)),
                TokKind::Ident => {
                    let word = self.text(single);
                    values.iter().find(|v| v.name == word).map(|v| v.value)
                }
                _ => None,
            },
            [first, rest @ ..] if first.kind == TokKind::Punct('-') => {
                self.eval_enum_expr(rest, values).and_then(i64::checked_neg)
            }
            [first, rest @ ..] if first.kind == TokKind::Punct('+') => {
                self.eval_enum_expr(rest, values)
            }
            [first, inner @ .., last]
                if first.kind == TokKind::Punct('(') && last.kind == TokKind::Punct(')') =>
            {
                self.eval_enum_expr(inner, values)
            }
            _ => None,
        }
    }

    fn parse_module(&mut self, attrs: &Attrs) -> Parsed<TypeDef> {
        self.bump(); // `module`
        let name = self.expect_ident("a module name")?;
        self.expect_punct('{')?;
        let mut module =
            Module { name, help_string: attrs.string("helpstring"), constants: Vec::new() };
        loop {
            if self.at_end() {
                return Err(format!("module '{}' not closed", module.name));
            }
            if self.is_punct('}') {
                self.bump();
                self.eat_semicolon();
                return Ok(TypeDef::Module(module));
            }
            let line = self.line();
            let start = self.pos;
            let result = if self.is_ident("const") {
                self.parse_constant()
            } else {
                Err("module function".to_owned())
            };
            match result {
                Ok(constant) => module.constants.push(constant),
                Err(reason) => {
                    self.diag(line, format!("{reason} in module '{}'; skipped", module.name));
                    self.pos = start;
                    self.skip_statement();
                }
            }
        }
    }

    fn parse_constant(&mut self) -> Parsed<Constant> {
        self.bump(); // `const`
        let ty = self.parse_type()?;
        let name = self.expect_ident("a constant name")?;
        self.expect_punct('=')?;
        let start = self.pos;
        while self.peek().is_some() && !self.is_punct(';') && !self.is_punct('}') {
            self.bump();
        }
        let value = self.span_text(self.toks.get(start..self.pos).unwrap_or(&[])).to_owned();
        self.expect_punct(';')?;
        if value.is_empty() {
            return Err(format!("constant '{name}' has no value"));
        }
        Ok(Constant { name, ty, value })
    }
}

/// A parameter before the logical rewrite.
struct RawParam {
    param: Param,
    retval: bool,
    lcid: bool,
}

fn is_plumbing(member: &Member) -> bool {
    member.flags.restricted && PLUMBING.contains(&member.name.as_str())
}

/// Parses a decimal or `0x` hex literal (an optional `-` included). Hex values from `0x80000000`
/// to `0xFFFFFFFF` read as 32-bit two's complement. Trailing `L`/`U` suffixes are ignored.
pub(crate) fn parse_int(text: &str) -> Option<i64> {
    let text = text.trim();
    let (negative, digits) = match text.strip_prefix('-') {
        Some(rest) => (true, rest.trim_start()),
        None => (false, text),
    };
    let digits = digits.trim_end_matches(['l', 'L', 'u', 'U']);
    let magnitude: i64 =
        if let Some(hex) = digits.strip_prefix("0x").or_else(|| digits.strip_prefix("0X")) {
            let raw = u64::from_str_radix(hex, 16).ok()?;
            match u32::try_from(raw) {
                Ok(small) => i64::from(i32::from_ne_bytes(small.to_ne_bytes())),
                Err(_) => i64::try_from(raw).ok()?,
            }
        } else {
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            digits.parse::<i64>().ok()?
        };
    if negative { magnitude.checked_neg() } else { Some(magnitude) }
}

/// Parses the text of an `id(...)` attribute into a dispatch id.
fn parse_dispid(text: &str) -> Option<i32> {
    i32::try_from(parse_int(text)?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_literals() {
        assert_eq!(parse_int("0"), Some(0));
        assert_eq!(parse_int("00000000"), Some(0));
        assert_eq!(parse_int("42"), Some(42));
        assert_eq!(parse_int("-7"), Some(-7));
        assert_eq!(parse_int("0x10"), Some(16));
        assert_eq!(parse_int("0x7fffffff"), Some(2_147_483_647));
        assert_eq!(parse_int("0x80000000"), Some(-2_147_483_648));
        assert_eq!(parse_int("0xFFFFFFFC"), Some(-4));
        assert_eq!(parse_int("0x100000000"), Some(4_294_967_296));
        assert_eq!(parse_int("12L"), Some(12));
        assert_eq!(parse_int("abc"), None);
        assert_eq!(parse_int(""), None);
        assert_eq!(parse_int("0xZZ"), None);
    }

    #[test]
    fn dispatch_ids() {
        assert_eq!(parse_dispid("0x60020000"), Some(1_610_743_808));
        assert_eq!(parse_dispid("0xfffffffd"), Some(-3));
        assert_eq!(parse_dispid("-5"), Some(-5));
        assert_eq!(parse_dispid("0x100000000"), None);
    }
}
