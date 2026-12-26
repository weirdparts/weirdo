//! Reads VHDL-2008, as far as circuits and their testbenches use it.
use crate::{
    Pos, Problem, Result,
    ast::*,
    lex::{Lexeme, RESERVED, Token, lex},
};
use std::rc::Rc;

pub fn parse(text: &str, file: u16, hardware: bool) -> Result<File> {
    let mut parser = Parser {
        words: lex(text, file, hardware)?,
        at: 0,
    };
    parser.file()
}

struct Parser {
    words: Vec<Lexeme>,
    at: usize,
}

type Exprs = Vec<Expr>;

impl Parser {
    fn token(&self) -> &Token {
        &self.words[self.at].token
    }

    fn ahead(&self, n: usize) -> &Token {
        &self.words[(self.at + n).min(self.words.len() - 1)].token
    }

    fn pos(&self) -> Pos {
        self.words[self.at].pos
    }

    fn next(&mut self) -> Lexeme {
        let word = self.words[self.at].clone();
        self.at = (self.at + 1).min(self.words.len() - 1);
        word
    }

    fn is(&self, word: &str) -> bool {
        matches!(self.token(), Token::Word(w) if **w == *word)
    }

    fn is_sym(&self, symbol: &str) -> bool {
        matches!(self.token(), Token::Sym(s) if *s == symbol)
    }

    fn take(&mut self, word: &str) -> bool {
        let found = self.is(word);
        if found {
            self.next();
        }
        found
    }

    fn take_sym(&mut self, symbol: &str) -> bool {
        let found = self.is_sym(symbol);
        if found {
            self.next();
        }
        found
    }

    fn found(&self) -> String {
        match self.token() {
            Token::End => "the end of the file".into(),
            _ => format!("`{}`", self.words[self.at].text),
        }
    }

    fn fail<T>(&self, wanted: &str) -> Result<T> {
        // A missing `;` belongs to the line before.
        let pos = match self.at.checked_sub(1).map(|n| &self.words[n]) {
            Some(last) if wanted == "`;`" && last.pos.line < self.pos().line => last.pos,
            _ => self.pos(),
        };
        Err(Problem::error(
            pos,
            format!("expected {wanted}, found {}", self.found()),
        ))
    }

    fn need(&mut self, word: &str) -> Result<()> {
        if self.take(word) {
            return Ok(());
        }
        self.fail(&format!("`{word}`"))
    }

    fn sym(&mut self, symbol: &str) -> Result<()> {
        if self.take_sym(symbol) {
            return Ok(());
        }
        self.fail(&format!("`{symbol}`"))
    }

    fn unsupported<T>(&self, what: &str) -> Result<T> {
        Err(Problem::error(
            self.pos(),
            format!("Weirdo doesn't support {what}"),
        ))
    }

    fn id(&mut self) -> Result<Id> {
        let word = &self.words[self.at];
        let id = match &word.token {
            Token::Word(low) if !RESERVED.contains(&&**low) => Id::new(&word.text, word.pos),
            Token::Extended(text) => Id {
                low: text.clone(),
                text: text.clone(),
                pos: word.pos,
            },
            Token::Word(low) => {
                return Err(Problem::error(
                    word.pos,
                    format!("expected a name, found `{low}`, which is a word of VHDL"),
                ));
            }
            _ => return self.fail("a name"),
        };
        self.next();
        Ok(id)
    }

    fn ids(&mut self) -> Result<Vec<Id>> {
        let mut out = vec![self.id()?];
        while self.take_sym(",") {
            out.push(self.id()?);
        }
        Ok(out)
    }

    /// `end`, with the words that may follow it, and `;`.
    fn end(&mut self, words: &[&str]) -> Result<Pos> {
        let pos = self.pos();
        self.need("end")?;
        for word in words {
            self.take(word);
        }
        if !self.is_sym(";") {
            if matches!(self.token(), Token::Str(_)) {
                self.next();
            } else {
                self.id()?;
            }
        }
        self.sym(";")?;
        Ok(pos)
    }

    // Files

    fn file(&mut self) -> Result<File> {
        let mut file = File::default();
        let mut context: Exprs = Vec::new();
        while *self.token() != Token::End {
            let pos = self.pos();
            if self.take("library") {
                self.ids()?;
                self.sym(";")?;
            } else if self.is("use") {
                context.extend(self.uses()?);
            } else if self.take("context") {
                let name = self.name()?;
                if self.take("is") {
                    let Kind::Name(id) = name.kind else {
                        return self.fail("a name");
                    };
                    let mut list = Vec::new();
                    while !self.is("end") {
                        if self.take("library") {
                            self.ids()?;
                            self.sym(";")?;
                        } else if self.take("context") {
                            list.push(self.name()?);
                            self.sym(";")?;
                        } else {
                            list.extend(self.uses()?);
                        }
                    }
                    self.end(&["context"])?;
                    file.contexts.push((id, list));
                } else {
                    context.push(name);
                    while self.take_sym(",") {
                        context.push(self.name()?);
                    }
                    self.sym(";")?;
                }
            } else if self.take("entity") {
                let entity = self.entity(std::mem::take(&mut context))?;
                file.entities.push(Rc::new(entity));
            } else if self.take("architecture") {
                let id = self.id()?;
                self.need("of")?;
                let of = self.id()?;
                self.need("is")?;
                let decls = self.decls()?;
                self.need("begin")?;
                let parts = self.parts()?;
                let end = self.end(&["architecture"])?;
                file.architectures.push(Rc::new(Architecture {
                    id,
                    of,
                    context: std::mem::take(&mut context),
                    block: Block { decls, parts },
                    end,
                }));
            } else if self.take("package") {
                let body = self.take("body");
                let id = self.id()?;
                self.need("is")?;
                if self.is("new") || self.is("generic") {
                    return self.unsupported("packages with generics");
                }
                let decls = self.decls()?;
                self.end(if body {
                    &["package", "body"]
                } else {
                    &["package"]
                })?;
                let package = Rc::new(Package {
                    id,
                    context: std::mem::take(&mut context),
                    decls,
                });
                match body {
                    true => file.bodies.push(package),
                    false => file.packages.push(package),
                }
            } else if self.take("configuration") {
                // Weirdo uses the last architecture of an entity.
                while !(self.is("end") && {
                    let named = matches!(self.ahead(1), Token::Word(w) if &**w != "for");
                    named || matches!(self.ahead(1), Token::Sym(";"))
                }) {
                    if *self.token() == Token::End {
                        return Err(Problem::error(pos, "this configuration has no end"));
                    }
                    self.next();
                }
                self.end(&["configuration"])?;
                context.clear();
            } else {
                return self.fail("`entity`, `architecture`, `package` or `use`");
            }
        }
        Ok(file)
    }

    fn uses(&mut self) -> Result<Exprs> {
        self.need("use")?;
        let mut out = vec![self.name()?];
        while self.take_sym(",") {
            out.push(self.name()?);
        }
        self.sym(";")?;
        Ok(out)
    }

    fn entity(&mut self, context: Exprs) -> Result<Entity> {
        let id = self.id()?;
        self.need("is")?;
        let (generics, ports) = self.header()?;
        let decls = self.decls()?;
        let parts = match self.take("begin") {
            true => self.parts()?,
            false => Vec::new(),
        };
        self.end(&["entity"])?;
        Ok(Entity {
            id,
            context,
            generics,
            ports,
            block: Block { decls, parts },
        })
    }

    /// `generic (...); port (...);`
    fn header(&mut self) -> Result<(Vec<Object>, Vec<Object>)> {
        let mut generics = Vec::new();
        let mut ports = Vec::new();
        if self.take("generic") {
            generics = self.interface(Class::Constant)?;
            self.sym(";")?;
        }
        if self.take("port") {
            ports = self.interface(Class::Signal)?;
            self.sym(";")?;
        }
        Ok((generics, ports))
    }

    /// The generics, ports or parameters in parentheses.
    fn interface(&mut self, class: Class) -> Result<Vec<Object>> {
        self.sym("(")?;
        let mut out = Vec::new();
        loop {
            let mut kind = None;
            for (word, class) in [
                ("constant", Class::Constant),
                ("signal", Class::Signal),
                ("variable", Class::Variable),
                ("file", Class::File),
            ] {
                if self.take(word) {
                    kind = Some(class);
                }
            }
            if self.is("type") || self.is("function") || self.is("package") {
                return self.unsupported("generics that are types, functions or packages");
            }
            let ids = self.ids()?;
            self.sym(":")?;
            let mode = if self.take("in") {
                Mode::In
            } else if self.take("out") || self.take("buffer") {
                Mode::Out
            } else if self.take("inout") {
                Mode::Inout
            } else {
                Mode::In
            };
            let ty = self.subtype()?;
            self.take("bus");
            let init = match self.take_sym(":=") {
                true => Some(self.expr()?),
                false => None,
            };
            for id in ids {
                out.push(Object {
                    class: kind.unwrap_or(match (class, mode) {
                        // `procedure p(x : out integer)` takes a variable.
                        (Class::Variable, Mode::In) => Class::Constant,
                        _ => class,
                    }),
                    id,
                    mode,
                    ty: ty.clone(),
                    init: init.clone(),
                });
            }
            if self.is_sym(")") {
                break;
            }
            self.sym(";")?;
            if self.is_sym(")") {
                return Err(Problem::error(
                    self.words[self.at - 1].pos,
                    "remove this `;`. The last one of a list has none",
                ));
            }
        }
        self.sym(")")?;
        Ok(out)
    }

    // Declarations

    fn decls(&mut self) -> Result<Vec<Decl>> {
        let mut out = Vec::new();
        while !self.is("begin") && !self.is("end") {
            self.decl(&mut out)?;
        }
        Ok(out)
    }

    fn decl(&mut self, out: &mut Vec<Decl>) -> Result<()> {
        if self.take("type") {
            let id = self.id()?;
            if self.take_sym(";") {
                out.push(Decl::Type(id, Definition::Incomplete));
                return Ok(());
            }
            self.need("is")?;
            let definition = self.definition()?;
            self.sym(";")?;
            out.push(Decl::Type(id, definition));
        } else if self.take("subtype") {
            let id = self.id()?;
            self.need("is")?;
            let ty = self.subtype()?;
            self.sym(";")?;
            out.push(Decl::Subtype(id, ty));
        } else if self.is("signal")
            || self.is("constant")
            || self.is("variable")
            || self.is("shared")
            || self.is("file")
        {
            self.objects(out)?;
        } else if self.take("alias") {
            let id = match self.token().clone() {
                Token::Char(c) => {
                    let pos = self.next().pos;
                    Id::new(&format!("'{c}'"), pos)
                }
                _ => self.id()?,
            };
            let ty = match self.take_sym(":") {
                true => Some(self.subtype()?),
                false => None,
            };
            self.need("is")?;
            let name = self.name()?;
            if self.take_sym("[") {
                while !self.take_sym("]") {
                    self.next();
                }
            }
            self.sym(";")?;
            out.push(Decl::Alias(id, ty, name));
        } else if self.is("function")
            || self.is("procedure")
            || self.is("pure")
            || self.is("impure")
        {
            let function = self.function()?;
            out.push(Decl::Function(Rc::new(function)));
        } else if self.take("component") {
            let id = self.id()?;
            self.take("is");
            let (generics, ports) = self.header()?;
            self.end(&["component"])?;
            out.push(Decl::Component(Rc::new(Component {
                id,
                generics,
                ports,
            })));
        } else if self.is("use") {
            out.push(Decl::Use(self.uses()?));
        } else if self.take("attribute") {
            let id = self.id()?;
            if self.take_sym(":") {
                self.name()?;
                self.sym(";")?;
                return Ok(());
            }
            self.need("of")?;
            let mut names = Vec::new();
            loop {
                match self.token() {
                    Token::Word(w) if matches!(&**w, "others" | "all") => {
                        self.next();
                    }
                    Token::Str(_) | Token::Char(_) => {
                        self.next();
                    }
                    _ => names.push(self.id()?),
                }
                if !self.take_sym(",") {
                    break;
                }
            }
            self.sym(":")?;
            self.next();
            self.need("is")?;
            let value = self.expr()?;
            self.sym(";")?;
            out.push(Decl::Attribute(id, names, value));
        } else if self.is("for") || self.is("disconnect") || self.is("group") {
            // A configuration for components, which bind by their names.
            while !self.take_sym(";") {
                self.next();
            }
            if self.is("end") && matches!(self.ahead(1), Token::Word(w) if &**w == "for") {
                self.end(&["for"])?;
            }
        } else if self.is("package") {
            return self.unsupported("packages inside others");
        } else {
            return self.fail("a declaration or `begin`");
        }
        Ok(())
    }

    fn objects(&mut self, out: &mut Vec<Decl>) -> Result<()> {
        let class = if self.take("signal") {
            Class::Signal
        } else if self.take("constant") {
            Class::Constant
        } else if self.take("shared") {
            self.need("variable")?;
            Class::Shared
        } else if self.take("variable") {
            Class::Variable
        } else {
            self.need("file")?;
            Class::File
        };
        let ids = self.ids()?;
        self.sym(":")?;
        let ty = self.subtype()?;
        let mut mode = Mode::In;
        let mut init = None;
        if class == Class::File {
            if self.take("open") {
                let kind = self.expr()?;
                if matches!(&kind.kind, Kind::Name(id) if &*id.low != "read_mode") {
                    mode = Mode::Out;
                }
            }
            if self.take("is") {
                self.take("in");
                if self.take("out") {
                    mode = Mode::Out;
                }
                init = Some(self.expr()?);
            }
        } else {
            self.take("bus");
            self.take("register");
            if self.take_sym(":=") {
                init = Some(self.expr()?);
            }
        }
        self.sym(";")?;
        for id in ids {
            out.push(Decl::Object(Object {
                class,
                id,
                mode,
                ty: ty.clone(),
                init: init.clone(),
            }));
        }
        Ok(())
    }

    fn definition(&mut self) -> Result<Definition> {
        if self.take_sym("(") {
            let mut names = Vec::new();
            loop {
                if let Token::Char(c) = *self.token() {
                    let pos = self.next().pos;
                    let text: Rc<str> = format!("'{c}'").into();
                    names.push(Id {
                        low: text.clone(),
                        text,
                        pos,
                    });
                } else {
                    names.push(self.id()?);
                }
                if !self.take_sym(",") {
                    break;
                }
            }
            self.sym(")")?;
            return Ok(Definition::Enum(names));
        }
        if self.take("range") {
            let range = self.range()?;
            if self.is("units") {
                return self.unsupported("your own units");
            }
            return Ok(Definition::Range(range));
        }
        if self.take("array") {
            self.sym("(")?;
            let mut ranges = Vec::new();
            loop {
                ranges.push(self.range()?);
                if !self.take_sym(",") {
                    break;
                }
            }
            self.sym(")")?;
            self.need("of")?;
            return Ok(Definition::Array(ranges, self.subtype()?));
        }
        if self.take("record") {
            let mut fields = Vec::new();
            while !self.is("end") {
                let ids = self.ids()?;
                self.sym(":")?;
                let ty = self.subtype()?;
                self.sym(";")?;
                fields.extend(ids.into_iter().map(|id| (id, ty.clone())));
            }
            self.need("end")?;
            self.need("record")?;
            if !self.is_sym(";") {
                self.id()?;
            }
            return Ok(Definition::Record(fields));
        }
        if self.take("access") {
            return Ok(Definition::Access(self.subtype()?));
        }
        if self.take("file") {
            self.need("of")?;
            self.subtype()?;
            return Ok(Definition::File);
        }
        if self.is("protected") {
            return self.unsupported("protected types");
        }
        self.fail("a type, such as `(idle, running)`, `array` or `record`")
    }

    fn function(&mut self) -> Result<Function> {
        let impure = self.take("impure");
        self.take("pure");
        let procedure = self.take("procedure");
        if !procedure {
            self.need("function")?;
        }
        let id = match self.token().clone() {
            Token::Str(name) => {
                let pos = self.next().pos;
                Id {
                    low: format!("\"{}\"", name.to_ascii_lowercase()).into(),
                    text: name,
                    pos,
                }
            }
            _ => self.id()?,
        };
        if self.is("is") && matches!(self.ahead(1), Token::Word(w) if &**w == "new")
            || self.is("generic")
        {
            return self.unsupported("functions with generics");
        }
        self.take("parameter");
        let params = match self.is_sym("(") {
            true => self.interface(if procedure {
                Class::Variable
            } else {
                Class::Constant
            })?,
            false => Vec::new(),
        };
        let result = match procedure {
            true => None,
            false => {
                self.need("return")?;
                Some(self.subtype()?)
            }
        };
        let body = if self.take("is") {
            let decls = self.decls()?;
            self.need("begin")?;
            let body = self.stmts()?;
            self.end(&["procedure", "function"])?;
            Some((decls, body))
        } else {
            self.sym(";")?;
            None
        };
        Ok(Function {
            id,
            procedure,
            impure,
            params,
            result,
            body,
        })
    }

    fn subtype(&mut self) -> Result<Subtype> {
        // `resolved std_ulogic` and `(resolved) std_ulogic_vector`
        if self.is_sym("(") {
            while !self.take_sym(")") {
                self.next();
            }
        }
        let mut mark = self.mark()?;
        if matches!(self.token(), Token::Word(w) if !RESERVED.contains(&&**w)) {
            mark = self.mark()?;
        }
        let limits = self.limits()?;
        Ok(Subtype { mark, limits })
    }

    /// The name of a type, without what limits it.
    fn mark(&mut self) -> Result<Expr> {
        let pos = self.pos();
        let mut name = Expr {
            pos,
            kind: Kind::Name(self.id()?),
        };
        loop {
            if self.take_sym(".") {
                name = Expr {
                    pos,
                    kind: Kind::Select(Box::new(name), self.id()?),
                };
            } else if self.is_sym("'")
                && matches!(self.ahead(1), Token::Word(w) if matches!(&**w, "subtype" | "base" | "element"))
            {
                self.next();
                name = Expr {
                    pos,
                    kind: Kind::Attr(Box::new(name), self.id()?, None),
                };
            } else {
                return Ok(name);
            }
        }
    }

    fn limits(&mut self) -> Result<Limits> {
        if self.take("range") {
            return Ok(Limits::Range(Box::new(self.range()?)));
        }
        if !self.take_sym("(") {
            return Ok(Limits::None);
        }
        // `(field(7 downto 0))` limits a record.
        if matches!(self.token(), Token::Word(_)) && matches!(self.ahead(1), Token::Sym("(")) {
            let from = self.at;
            let mut fields = Vec::new();
            loop {
                let id = self.id()?;
                let limits = self.limits()?;
                fields.push((id, limits));
                if !self.take_sym(",") {
                    break;
                }
            }
            if self.take_sym(")") {
                return Ok(Limits::Record(fields));
            }
            self.at = from;
        }
        let mut ranges = Vec::new();
        loop {
            if self.is("open") {
                let pos = self.next().pos;
                ranges.push(Expr {
                    pos,
                    kind: Kind::Open,
                });
            } else {
                ranges.push(self.range()?);
            }
            if !self.take_sym(",") {
                break;
            }
        }
        self.sym(")")?;
        let inner = match self.is_sym("(") {
            true => self.limits()?,
            false => Limits::None,
        };
        Ok(Limits::Index(ranges, Box::new(inner)))
    }

    // Expressions

    /// `7 downto 0`, `x'range`, `natural range <>`, a type or one value.
    fn range(&mut self) -> Result<Expr> {
        let pos = self.pos();
        let left = self.simple()?;
        for (word, down) in [("to", false), ("downto", true)] {
            if self.take(word) {
                let right = self.simple()?;
                return Ok(Expr {
                    pos,
                    kind: Kind::Range(Box::new(left), down, Box::new(right)),
                });
            }
        }
        if self.take("range") {
            let limits = if self.take_sym("<>") {
                Limits::None
            } else {
                Limits::Range(Box::new(self.range()?))
            };
            return Ok(Expr {
                pos,
                kind: Kind::Subtype(Box::new(Subtype { mark: left, limits })),
            });
        }
        Ok(left)
    }

    fn unary(pos: Pos, op: Op, value: Expr) -> Expr {
        Expr {
            pos,
            kind: Kind::Unary(op, Box::new(value)),
        }
    }

    fn binary(pos: Pos, op: Op, a: Expr, b: Expr) -> Expr {
        Expr {
            pos,
            kind: Kind::Binary(op, Box::new(a), Box::new(b)),
        }
    }

    fn operator(&self, list: &[Op]) -> Option<Op> {
        list.iter().copied().find(|op| match self.token() {
            Token::Word(word) => **word == *op.text(),
            Token::Sym(symbol) => *symbol == op.text(),
            _ => false,
        })
    }

    pub fn expr(&mut self) -> Result<Expr> {
        const LOGIC: [Op; 6] = [Op::And, Op::Or, Op::Nand, Op::Nor, Op::Xor, Op::Xnor];
        if self.is_sym("??") {
            let pos = self.next().pos;
            return Ok(Self::unary(pos, Op::Truth, self.primary()?));
        }
        let mut left = self.relation()?;
        let mut first: Option<Op> = None;
        while let Some(op) = self.operator(&LOGIC) {
            let pos = self.next().pos;
            if first.is_some_and(|first| first != op) {
                return Err(Problem::error(
                    pos,
                    format!(
                        "add parentheses: VHDL has no order for `{}` and `{}`",
                        first.unwrap().text(),
                        op.text()
                    ),
                ));
            }
            first = Some(op);
            left = Self::binary(pos, op, left, self.relation()?);
        }
        Ok(left)
    }

    fn relation(&mut self) -> Result<Expr> {
        const RELATIONS: [Op; 12] = [
            Op::Eq,
            Op::Ne,
            Op::Lt,
            Op::Le,
            Op::Gt,
            Op::Ge,
            Op::MatchEq,
            Op::MatchNe,
            Op::MatchLt,
            Op::MatchLe,
            Op::MatchGt,
            Op::MatchGe,
        ];
        let left = self.shift()?;
        if let Some(op) = self.operator(&RELATIONS) {
            let pos = self.next().pos;
            return Ok(Self::binary(pos, op, left, self.shift()?));
        }
        Ok(left)
    }

    fn shift(&mut self) -> Result<Expr> {
        const SHIFTS: [Op; 6] = [Op::Sll, Op::Srl, Op::Sla, Op::Sra, Op::Rol, Op::Ror];
        let left = self.simple()?;
        if let Some(op) = self.operator(&SHIFTS) {
            let pos = self.next().pos;
            return Ok(Self::binary(pos, op, left, self.simple()?));
        }
        Ok(left)
    }

    fn simple(&mut self) -> Result<Expr> {
        let pos = self.pos();
        let mut left = if self.take_sym("-") {
            Self::unary(pos, Op::Sub, self.term()?)
        } else {
            self.take_sym("+");
            self.term()?
        };
        while let Some(op) = self.operator(&[Op::Add, Op::Sub, Op::Concat]) {
            let pos = self.next().pos;
            left = Self::binary(pos, op, left, self.term()?);
        }
        Ok(left)
    }

    fn term(&mut self) -> Result<Expr> {
        let mut left = self.factor()?;
        while let Some(op) = self.operator(&[Op::Mul, Op::Div, Op::Mod, Op::Rem]) {
            let pos = self.next().pos;
            left = Self::binary(pos, op, left, self.factor()?);
        }
        Ok(left)
    }

    fn factor(&mut self) -> Result<Expr> {
        let pos = self.pos();
        let unary = [
            Op::Abs,
            Op::Not,
            Op::And,
            Op::Or,
            Op::Nand,
            Op::Nor,
            Op::Xor,
            Op::Xnor,
        ];
        if let Some(op) = self.operator(&unary) {
            self.next();
            return Ok(Self::unary(pos, op, self.primary()?));
        }
        let left = self.primary()?;
        if self.is_sym("**") {
            let pos = self.next().pos;
            return Ok(Self::binary(pos, Op::Pow, left, self.primary()?));
        }
        Ok(left)
    }

    fn primary(&mut self) -> Result<Expr> {
        let pos = self.pos();
        let number = match *self.token() {
            Token::Int(value) => Some(Kind::Int(value)),
            Token::Real(value) => Some(Kind::Real(value)),
            _ => None,
        };
        if let Some(kind) = number {
            self.next();
            let value = Expr { pos, kind };
            if matches!(self.token(), Token::Word(w) if matches!(&**w, "fs" | "ps" | "ns" | "us" | "ms" | "sec" | "min" | "hr"))
            {
                let unit = self.id()?;
                return Ok(Expr {
                    pos,
                    kind: Kind::Physical(Box::new(value), unit),
                });
            }
            return Ok(value);
        }
        let kind = match self.token().clone() {
            Token::Char(c) => Kind::Char(c),
            Token::Bits(bits) => Kind::Bits(bits),
            Token::Str(text) => {
                // `"+"(a, b)`
                if matches!(self.ahead(1), Token::Sym("(")) {
                    self.next();
                    let id = Id {
                        low: format!("\"{}\"", text.to_ascii_lowercase()).into(),
                        text,
                        pos,
                    };
                    return self.suffixes(Expr {
                        pos,
                        kind: Kind::Name(id),
                    });
                }
                Kind::Str(text)
            }
            Token::Sym("(") => {
                let list = self.arguments()?;
                // Parentheses around one value only group it.
                if let [
                    Assoc {
                        choices,
                        value: value @ Expr { kind, .. },
                    },
                ] = &list[..]
                    && choices.is_empty()
                    && !matches!(kind, Kind::Range(..) | Kind::Subtype(_) | Kind::Open)
                {
                    return self.suffixes(value.clone());
                }
                let value = Expr {
                    pos,
                    kind: Kind::Aggregate(Rc::new(list)),
                };
                return Ok(value);
            }
            Token::Word(word) if &*word == "new" => {
                return self.unsupported("`new`");
            }
            Token::Word(word) if &*word == "null" => {
                return self.unsupported("`null` as a value");
            }
            Token::Word(word) if !RESERVED.contains(&&*word) => return self.name(),
            Token::Extended(_) => return self.name(),
            Token::Sym("<<") => return self.unsupported("names in other entities (`<< ... >>`)"),
            _ => return self.fail("a value"),
        };
        self.next();
        Ok(Expr { pos, kind })
    }

    fn name(&mut self) -> Result<Expr> {
        let pos = self.pos();
        let kind = Kind::Name(self.id()?);
        self.suffixes(Expr { pos, kind })
    }

    fn suffixes(&mut self, mut name: Expr) -> Result<Expr> {
        loop {
            let pos = name.pos;
            if self.take_sym(".") {
                let id = match self.token().clone() {
                    Token::Word(w) if &*w == "all" => {
                        let pos = self.next().pos;
                        Id::new("all", pos)
                    }
                    Token::Str(text) => {
                        let pos = self.next().pos;
                        Id::new(&format!("\"{text}\""), pos)
                    }
                    Token::Char(c) => {
                        let pos = self.next().pos;
                        Id::new(&format!("'{c}'"), pos)
                    }
                    _ => self.id()?,
                };
                name = Expr {
                    pos,
                    kind: Kind::Select(Box::new(name), id),
                };
            } else if self.is_sym("(") {
                let list = self.arguments()?;
                name = Expr {
                    pos,
                    kind: Kind::Call(Box::new(name), Rc::new(list)),
                };
            } else if self.is_sym("'") {
                self.next();
                if self.is_sym("(") {
                    let pos = self.pos();
                    let list = self.arguments()?;
                    let value = match &list[..] {
                        [one] if one.choices.is_empty() => one.value.clone(),
                        _ => Expr {
                            pos,
                            kind: Kind::Aggregate(Rc::new(list)),
                        },
                    };
                    name = Expr {
                        pos: name.pos,
                        kind: Kind::Qualified(Box::new(name), Box::new(value)),
                    };
                    continue;
                }
                let word = self.next();
                let Token::Word(_) = word.token else {
                    self.at -= 1;
                    return self.fail("an attribute, such as `length`");
                };
                let id = Id::new(&word.text, word.pos);
                let argument = if self.is_sym("(")
                    && !matches!(&*id.low, "range" | "reverse_range" | "subtype" | "element")
                    || self.is_sym("(") && matches!(self.ahead(1), Token::Int(_))
                {
                    self.next();
                    let value = self.expr()?;
                    self.sym(")")?;
                    Some(Box::new(value))
                } else {
                    None
                };
                name = Expr {
                    pos,
                    kind: Kind::Attr(Box::new(name), id, argument),
                };
            } else {
                return Ok(name);
            }
        }
    }

    /// `(a, b => c, others => d)`
    fn arguments(&mut self) -> Result<Vec<Assoc>> {
        self.sym("(")?;
        let mut out = Vec::new();
        loop {
            let first = self.argument()?;
            let mut choices = vec![first];
            while self.take_sym("|") {
                choices.push(self.argument()?);
            }
            if self.take_sym("=>") {
                let value = self.argument()?;
                out.push(Assoc { choices, value });
            } else if choices.len() == 1 {
                out.push(Assoc {
                    choices: Vec::new(),
                    value: choices.pop().unwrap(),
                });
            } else {
                return self.fail("`=>`");
            }
            if !self.take_sym(",") {
                break;
            }
        }
        self.sym(")")?;
        Ok(out)
    }

    /// A choice or an argument: a value, a range, `open` or `others`.
    fn argument(&mut self) -> Result<Expr> {
        let pos = self.pos();
        for (word, kind) in [("open", Kind::Open), ("others", Kind::Others)] {
            if self.take(word) {
                return Ok(Expr { pos, kind });
            }
        }
        let left = self.expr()?;
        for (word, down) in [("to", false), ("downto", true)] {
            if self.take(word) {
                let right = self.simple()?;
                return Ok(Expr {
                    pos,
                    kind: Kind::Range(Box::new(left), down, Box::new(right)),
                });
            }
        }
        if self.take("range") {
            let limits = Limits::Range(Box::new(self.range()?));
            return Ok(Expr {
                pos,
                kind: Kind::Subtype(Box::new(Subtype { mark: left, limits })),
            });
        }
        Ok(left)
    }

    fn choices(&mut self) -> Result<Exprs> {
        let mut out = vec![self.argument()?];
        while self.take_sym("|") {
            out.push(self.argument()?);
        }
        Ok(out)
    }

    // Statements

    fn stmts(&mut self) -> Result<Vec<Stmt>> {
        let mut out = Vec::new();
        while !["end", "elsif", "else", "when"].iter().any(|w| self.is(w)) {
            if *self.token() == Token::End {
                return self.fail("`end`");
            }
            out.push(self.stmt()?);
        }
        Ok(out)
    }

    fn label(&mut self) -> Option<Id> {
        let named = matches!(self.token(), Token::Word(w) if !RESERVED.contains(&&**w))
            || matches!(self.token(), Token::Extended(_));
        if named && matches!(self.ahead(1), Token::Sym(":")) {
            let id = self.id().ok();
            self.next();
            return id;
        }
        None
    }

    fn stmt(&mut self) -> Result<Stmt> {
        let label = self.label();
        let pos = self.pos();
        let kind = if self.take("if") {
            let mut arms = Vec::new();
            loop {
                let condition = self.expr()?;
                self.need("then")?;
                arms.push((condition, self.stmts()?));
                if !self.take("elsif") {
                    break;
                }
            }
            let rest = match self.take("else") {
                true => Some(self.stmts()?),
                false => None,
            };
            self.close("if")?;
            Do::If(arms, rest)
        } else if self.take("case") {
            let matching = self.take_sym("?");
            let on = self.expr()?;
            self.need("is")?;
            let mut arms = Vec::new();
            while self.take("when") {
                let choices = self.choices()?;
                self.sym("=>")?;
                let body = self.stmts()?;
                arms.push(Arm { choices, body });
            }
            self.need("end")?;
            self.need("case")?;
            self.take_sym("?");
            if !self.is_sym(";") {
                self.id()?;
            }
            self.sym(";")?;
            Do::Case { on, matching, arms }
        } else if self.take("for") {
            let id = self.id()?;
            self.need("in")?;
            let range = self.range()?;
            self.need("loop")?;
            let body = self.stmts()?;
            self.close("loop")?;
            Do::For(id, range, body)
        } else if self.is("while") || self.is("loop") {
            let condition = match self.take("while") {
                true => Some(self.expr()?),
                false => None,
            };
            self.need("loop")?;
            let body = self.stmts()?;
            self.close("loop")?;
            Do::While(condition, body)
        } else if self.is("exit") || self.is("next") {
            let exit = self.is("exit");
            self.next();
            let target = match self.is("when") || self.is_sym(";") {
                true => None,
                false => Some(self.id()?),
            };
            let condition = match self.take("when") {
                true => Some(self.expr()?),
                false => None,
            };
            self.sym(";")?;
            match exit {
                true => Do::Exit(target, condition),
                false => Do::Next(target, condition),
            }
        } else if self.take("return") {
            let value = match self.is_sym(";") {
                true => None,
                false => Some(self.expr()?),
            };
            self.sym(";")?;
            Do::Return(value)
        } else if self.take("null") {
            self.sym(";")?;
            Do::Null
        } else if self.take("wait") {
            let mut on = Vec::new();
            if self.take("on") {
                on.push(self.name()?);
                while self.take_sym(",") {
                    on.push(self.name()?);
                }
            }
            let until = match self.take("until") {
                true => Some(self.expr()?),
                false => None,
            };
            let time = match self.take("for") {
                true => Some(self.expr()?),
                false => None,
            };
            self.sym(";")?;
            Do::Wait { on, until, time }
        } else if self.is("assert") || self.is("report") {
            self.assertion()?
        } else if self.take("with") {
            self.selected(true)?
        } else {
            self.assignment(true)?
        };
        Ok(Stmt { pos, label, kind })
    }

    fn close(&mut self, word: &str) -> Result<()> {
        self.need("end")?;
        self.need(word)?;
        if !self.is_sym(";") {
            self.id()?;
        }
        self.sym(";")
    }

    fn assertion(&mut self) -> Result<Do> {
        let condition = match self.take("assert") {
            true => Some(self.expr()?),
            false => None,
        };
        let message = match self.take("report") {
            true => Some(self.expr()?),
            false => None,
        };
        let severity = match self.take("severity") {
            true => Some(self.expr()?),
            false => None,
        };
        self.sym(";")?;
        Ok(Do::Assert {
            condition,
            message,
            severity,
        })
    }

    fn target(&mut self) -> Result<Expr> {
        match self.is_sym("(") {
            true => self.primary(),
            false => self.name(),
        }
    }

    fn delay(&mut self) -> Result<()> {
        if self.is("force") || self.is("release") {
            return self.unsupported("`force` and `release`");
        }
        self.take("guarded");
        self.take("transport");
        if self.take("reject") {
            self.expr()?;
        }
        self.take("inertial");
        Ok(())
    }

    fn waves(&mut self, signal: bool) -> Result<Vec<Wave>> {
        if self.take("unaffected") {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        loop {
            let value = self.expr()?;
            let after = match signal && self.take("after") {
                true => Some(self.expr()?),
                false => None,
            };
            out.push(Wave { value, after });
            if !signal || !self.take_sym(",") {
                return Ok(out);
            }
        }
    }

    /// An assignment or the call of a procedure.
    fn assignment(&mut self, sequential: bool) -> Result<Do> {
        let target = self.target()?;
        let signal = if self.take_sym("<=") {
            true
        } else if self.is_sym(":=") && !sequential {
            return Err(Problem::error(
                self.pos(),
                "signals take values with `<=`. `:=` is for variables, in a process",
            ));
        } else if self.take_sym(":=") {
            false
        } else if self.is_sym(";") {
            self.next();
            return Ok(Do::Call(target));
        } else if self.is_sym("=") {
            return Err(Problem::error(
                self.pos(),
                "`=` compares. Use `<=` for a signal, or `:=` for a variable",
            ));
        } else {
            return self.fail("`<=`, `:=` or `;`");
        };
        if signal {
            self.delay()?;
        }
        let mut list = Vec::new();
        loop {
            let waves = self.waves(signal)?;
            let condition = match self.take("when") {
                true => Some(self.expr()?),
                false => None,
            };
            let last = condition.is_none();
            list.push((waves, condition));
            if last || !self.take("else") {
                break;
            }
        }
        self.sym(";")?;
        Ok(match signal {
            true => Do::Signal(target, Source::When(list)),
            false => Do::Variable(target, Source::When(list)),
        })
    }

    /// After `with`.
    fn selected(&mut self, sequential: bool) -> Result<Do> {
        let on = self.expr()?;
        self.need("select")?;
        let matching = self.take_sym("?");
        let target = self.target()?;
        let signal = !sequential || !self.is_sym(":=");
        self.sym(if signal { "<=" } else { ":=" })?;
        if signal {
            self.delay()?;
        }
        let mut arms = Vec::new();
        loop {
            let waves = self.waves(signal)?;
            self.need("when")?;
            arms.push((waves, self.choices()?));
            if !self.take_sym(",") {
                break;
            }
        }
        self.sym(";")?;
        let source = Source::Select { on, matching, arms };
        Ok(match signal {
            true => Do::Signal(target, source),
            false => Do::Variable(target, source),
        })
    }

    fn parts(&mut self) -> Result<Vec<Concurrent>> {
        let mut out = Vec::new();
        while !["end", "elsif", "else", "when"].iter().any(|w| self.is(w)) {
            if *self.token() == Token::End {
                return self.fail("`end`");
            }
            out.push(self.part()?);
        }
        Ok(out)
    }

    /// What a branch of `generate` holds.
    fn generated(&mut self) -> Result<Block> {
        // `alternative : ` in front of the declarations.
        let mut decls = Vec::new();
        while [
            "signal",
            "constant",
            "type",
            "subtype",
            "function",
            "procedure",
            "pure",
            "impure",
            "component",
            "attribute",
            "alias",
            "shared",
            "file",
            "use",
        ]
        .iter()
        .any(|w| self.is(w))
        {
            self.decl(&mut decls)?;
        }
        self.take("begin");
        let parts = self.parts()?;
        // `end;` or `end alternative;` before the next branch.
        if self.is("end") && !matches!(self.ahead(1), Token::Word(w) if &**w == "generate") {
            self.end(&[])?;
        }
        Ok(Block { decls, parts })
    }

    fn part(&mut self) -> Result<Concurrent> {
        let label = self.label();
        let pos = self.pos();
        self.take("postponed");
        let part = if self.take("process") {
            let to = if self.take_sym("(") {
                let to = if self.take("all") {
                    Sensitivity::All
                } else {
                    let mut names = vec![self.name()?];
                    while self.take_sym(",") {
                        names.push(self.name()?);
                    }
                    Sensitivity::To(names)
                };
                self.sym(")")?;
                to
            } else {
                Sensitivity::None
            };
            self.take("is");
            let decls = self.decls()?;
            self.need("begin")?;
            let body = self.stmts()?;
            self.need("end")?;
            self.take("postponed");
            self.need("process")?;
            if !self.is_sym(";") {
                self.id()?;
            }
            self.sym(";")?;
            Part::Process { to, decls, body }
        } else if self.is("assert") {
            Part::Always(Stmt {
                pos,
                label: label.clone(),
                kind: self.assertion()?,
            })
        } else if self.take("with") {
            Part::Always(Stmt {
                pos,
                label: label.clone(),
                kind: self.selected(false)?,
            })
        } else if self.take("block") {
            self.take("is");
            let decls = self.decls()?;
            self.need("begin")?;
            let parts = self.parts()?;
            self.end(&["block"])?;
            Part::Block(Block { decls, parts })
        } else if self.take("for") {
            let id = self.id()?;
            self.need("in")?;
            let range = self.range()?;
            self.need("generate")?;
            let block = self.generated()?;
            self.end(&["generate"])?;
            Part::For(id, range, block)
        } else if self.take("if") {
            let mut arms = Vec::new();
            self.label();
            let condition = self.expr()?;
            self.need("generate")?;
            arms.push((Some(condition), self.generated()?));
            loop {
                if self.take("elsif") {
                    self.label();
                    let condition = self.expr()?;
                    self.need("generate")?;
                    arms.push((Some(condition), self.generated()?));
                } else if self.take("else") {
                    self.label();
                    self.need("generate")?;
                    arms.push((None, self.generated()?));
                } else {
                    break;
                }
            }
            self.end(&["generate"])?;
            Part::If(arms)
        } else if self.take("case") {
            let on = self.expr()?;
            self.need("generate")?;
            let mut arms = Vec::new();
            while self.take("when") {
                self.label();
                let choices = self.choices()?;
                self.sym("=>")?;
                arms.push((choices, self.generated()?));
            }
            self.end(&["generate"])?;
            Part::Case(on, arms)
        } else if self.take("entity") {
            let name = self.name()?;
            self.instance(Unit::Entity(name))?
        } else if self.take("configuration") {
            return self.unsupported("instances of configurations");
        } else if self.take("component") {
            let name = self.name()?;
            self.instance(Unit::Component(name))?
        } else {
            let from = self.at;
            let name = self.target()?;
            if self.is("generic") || self.is("port") {
                self.instance(Unit::Component(name))?
            } else {
                self.at = from;
                Part::Always(Stmt {
                    pos,
                    label: label.clone(),
                    kind: self.assignment(false)?,
                })
            }
        };
        Ok(Concurrent { pos, label, part })
    }

    fn instance(&mut self, unit: Unit) -> Result<Part> {
        let mut generics = Vec::new();
        let mut ports = Vec::new();
        if self.take("generic") {
            self.need("map")?;
            generics = self.arguments()?;
        }
        if self.take("port") {
            self.need("map")?;
            ports = self.arguments()?;
        }
        self.sym(";")?;
        Ok(Part::Instance {
            unit,
            generics: Rc::new(generics),
            ports: Rc::new(ports),
        })
    }
}
