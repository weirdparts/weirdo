//! `#[command]` functions, which the host calls, and queues between the two.
//!
//! Both become plain items of the language before the compiler reads them. A
//! queue is an array: how many bytes ever went in, how many came out, and
//! the bytes. Each count is one register, which only one side writes.
use crate::{Ctx, R, Ty, err, parse_ty};
use proc_macro2::Span;
use quote::quote_spanned;
use std::collections::HashMap;
use syn::{
    Expr, Item, Pat, parse_quote_spanned,
    spanned::Spanned,
    visit_mut::{self, VisitMut},
};

/// Takes the command that waits, and answers it.
pub(crate) const SERVE: &str = "__serve";
/// The registers before the bytes of a queue.
pub const QUEUE_COUNTS: u8 = 2;
/// The most that the arguments of a command can take.
pub const MOST_ARGUMENTS: u8 = 16;

/// A function that the host calls.
#[derive(Clone)]
pub struct HostCommand {
    /// Its name.
    pub name: String,
    /// The byte in the mailbox that calls it.
    pub number: u8,
    /// The data register of the first argument. The others follow it.
    pub index: u8,
    /// Name and type of each argument.
    pub arguments: Vec<(String, Ty)>,
    /// What it returns. One byte comes back in the mailbox, a `u16` in the
    /// registers after the arguments.
    pub returns: Ty,
    /// The original item, for attributes and visibility.
    pub item: syn::ItemFn,
}

impl HostCommand {
    /// The registers that its arguments take.
    pub fn bytes(&self) -> u8 {
        self.arguments.iter().map(|(_, ty)| ty.bytes()).sum()
    }
    /// The registers of its arguments and its result.
    pub(crate) fn registers(&self) -> u8 {
        self.bytes() + if self.returns == Ty::U16 { 2 } else { 0 }
    }
}

/// Which way a queue goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    /// The program calls `pop`.
    ToPioc,
    /// The program calls `push`.
    ToHost,
}

/// A queue in a `static`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Queue {
    /// How many bytes fit.
    pub size: u8,
    /// Which way it goes.
    pub direction: Direction,
}

/// What the compiler reads instead of the items of a module.
pub(crate) struct Lowered {
    pub items: Vec<Item>,
    pub commands: Vec<syn::ItemFn>,
    pub queues: HashMap<String, Queue>,
}

pub(crate) fn lower(cx: &Ctx, items: &[Item]) -> R<Lowered> {
    let mut items = items.to_vec();
    let mut commands = Vec::new();
    let mut sizes = HashMap::new();
    for item in &mut items {
        match item {
            Item::Static(s) => {
                if let Some(size) = queue_size(cx, s)? {
                    sizes.insert(s.ident.to_string(), size);
                    let all = usize::from(size + QUEUE_COUNTS);
                    let all = syn::LitInt::new(&all.to_string(), s.ty.span());
                    s.ty = parse_quote_spanned!(s.ty.span()=> [u8; #all]);
                    s.expr = parse_quote_spanned!(s.expr.span()=> [0; #all]);
                    let token = syn::token::Mut(s.ident.span());
                    s.mutability = syn::StaticMutability::Mut(token);
                }
            }
            Item::Fn(f) if is_command(f) => commands.push(f.clone()),
            _ => {}
        }
    }
    let mut pass = Pass {
        sizes: &sizes,
        directions: HashMap::new(),
        takes: Vec::new(),
        mailbox: None,
        within: false,
        error: None,
    };
    for item in &mut items {
        if let Item::Fn(f) = item {
            pass.within = is_command(f);
            pass.visit_item_fn_mut(f);
        }
    }
    let Pass {
        directions,
        takes,
        mailbox,
        error,
        ..
    } = pass;
    if let Some(e) = error {
        return Err(e);
    }
    match (commands.first(), takes.first()) {
        (Some(command), None) => {
            return err(
                &command.sig.ident,
                "the program never takes a command. Call `host::poll()` in its loop, or `host::serve()` to wait for one",
            );
        }
        (None, Some(at)) => {
            return Err(syn::Error::new(
                *at,
                "the program has no command. Put `#[command]` before a function that the host calls",
            ));
        }
        (Some(_), Some(_)) => {
            if let Some(at) = mailbox {
                return Err(syn::Error::new(
                    at,
                    "a program with `#[command]` functions gets its commands from `host::poll()` or `host::serve()`",
                ));
            }
            items.push(serve(&commands, takes.len() == 1)?);
        }
        (None, None) => {}
    }
    let queues = sizes
        .into_iter()
        .map(|(name, size)| {
            let direction = directions.get(&name).copied();
            let direction = direction.unwrap_or(Direction::ToPioc);
            (name, Queue { size, direction })
        })
        .collect();
    Ok(Lowered {
        items,
        commands,
        queues,
    })
}

pub(crate) fn is_command(f: &syn::ItemFn) -> bool {
    f.attrs.iter().any(|a| a.path().is_ident("command"))
}

/// The function that takes the command that waits, calls its function and
/// answers.
fn serve(commands: &[syn::ItemFn], inline: bool) -> R<Item> {
    let mut arms = Vec::new();
    for (number, f) in (1u8..).zip(commands) {
        let name = &f.sig.ident;
        let returns = match &f.sig.output {
            syn::ReturnType::Default => Ty::Unit,
            syn::ReturnType::Type(_, t) => parse_ty(t)?,
        };
        let at = name.span();
        arms.push(match returns {
            Ty::U8 => quote_spanned!(at=> #number => host::send(#name()),),
            Ty::Bool => quote_spanned!(at=> #number => host::send(#name() as u8),),
            _ => quote_spanned!(at=> #number => { #name(); host::send(0); }),
        });
    }
    let at = commands[0].sig.ident.span();
    let name = syn::Ident::new(SERVE, at);
    let inline = inline.then(|| quote_spanned!(at=> #[inline]));
    Ok(parse_quote_spanned! {at=>
        #inline
        fn #name() {
            host::clear_interrupt();
            match sfr::read(sfr::CTRL_WR) {
                #(#arms)*
                _ => host::send(0),
            }
        }
    })
}

/// The size of `static NAME: Queue<N>`.
fn queue_size(cx: &Ctx, s: &syn::ItemStatic) -> R<Option<u8>> {
    let syn::Type::Path(path) = &*s.ty else {
        return Ok(None);
    };
    let Some(last) = path.path.segments.last().filter(|s| s.ident == "Queue") else {
        return Ok(None);
    };
    let size = match &last.arguments {
        syn::PathArguments::AngleBracketed(a) if a.args.len() == 1 => match &a.args[0] {
            syn::GenericArgument::Const(e) => cx.const_eval(e, 8)?,
            syn::GenericArgument::Type(syn::Type::Path(p)) => {
                let e = Expr::Path(syn::ExprPath {
                    attrs: Vec::new(),
                    qself: None,
                    path: p.path.clone(),
                });
                cx.const_eval(&e, 8)?
            }
            _ => None,
        },
        _ => None,
    };
    match size {
        Some(n @ (2 | 4 | 8 | 16)) => Ok(Some(n as u8)),
        _ => err(
            &s.ty,
            "a queue holds 2, 4, 8 or 16 bytes, such as `Queue<8>`",
        ),
    }
}

/// Rewrites what functions do with queues and commands.
struct Pass<'a> {
    sizes: &'a HashMap<String, u8>,
    directions: HashMap<String, Direction>,
    /// Each place that takes a command.
    takes: Vec<Span>,
    /// A place that reads the mailbox itself.
    mailbox: Option<Span>,
    /// Inside a command.
    within: bool,
    error: Option<syn::Error>,
}

impl Pass<'_> {
    fn fail(&mut self, at: impl Spanned, text: &str) {
        let e = syn::Error::new(at.span(), text);
        match &mut self.error {
            Some(all) => all.combine(e),
            None => self.error = Some(e),
        }
    }
    /// A queue and the method called on it.
    fn queue(&self, e: &Expr) -> Option<(syn::Ident, u8, syn::ExprMethodCall)> {
        let Expr::MethodCall(m) = e else { return None };
        let Expr::Path(p) = &*m.receiver else {
            return None;
        };
        let name = p.path.get_ident()?;
        let size = *self.sizes.get(&name.to_string())?;
        Some((name.clone(), size, m.clone()))
    }
    fn goes(&mut self, name: &syn::Ident, direction: Direction) {
        let before = self.directions.insert(name.to_string(), direction);
        if before.is_some_and(|before| before != direction) {
            self.fail(
                name,
                "a queue goes one way. Use one for `push` and another for `pop`",
            );
        }
    }
    /// `let Some(x) = QUEUE.pop()`, as whether there is a byte and what takes it.
    fn pop(&mut self, cond: &Expr) -> Option<(Expr, Vec<syn::Stmt>)> {
        let Expr::Let(l) = cond else { return None };
        let (name, size, m) = self.queue(&l.expr)?;
        if m.method != "pop" {
            return None;
        }
        self.goes(&name, Direction::ToPioc);
        let at = l.span();
        let bound = match &*l.pat {
            Pat::TupleStruct(ts)
                if ts.path.segments.last().is_some_and(|s| s.ident == "Some")
                    && ts.elems.len() == 1 =>
            {
                &ts.elems[0]
            }
            _ => {
                self.fail(&l.pat, "expected `Some(x)`");
                return None;
            }
        };
        let mask = size - 1;
        let take: syn::Stmt = match bound {
            Pat::Wild(_) => parse_quote_spanned!(at=> {}),
            bound => parse_quote_spanned!(at=> let #bound: u8 = #name[2 + (#name[1] & #mask)];),
        };
        let count: syn::Stmt = parse_quote_spanned!(at=> #name[1] += 1;);
        Some((
            parse_quote_spanned!(at=> #name[0] != #name[1]),
            vec![take, count],
        ))
    }
}

impl VisitMut for Pass<'_> {
    fn visit_expr_mut(&mut self, e: &mut Expr) {
        match e {
            Expr::If(i) => {
                if let Some((cond, take)) = self.pop(&i.cond) {
                    *i.cond = cond;
                    i.then_branch.stmts.splice(0..0, take);
                }
            }
            Expr::While(w) => {
                if let Some((cond, take)) = self.pop(&w.cond) {
                    *w.cond = cond;
                    w.body.stmts.splice(0..0, take);
                }
            }
            _ => {}
        }
        visit_mut::visit_expr_mut(self, e);
        if let Some((name, size, m)) = self.queue(e) {
            let at = m.span();
            let mask = size - 1;
            let takes = usize::from(m.method == "push");
            if m.args.len() != takes {
                self.fail(&m, &format!("`{}` takes {takes} argument(s)", m.method));
                return;
            }
            *e = match m.method.to_string().as_str() {
                "push" => {
                    self.goes(&name, Direction::ToHost);
                    let value = &m.args[0];
                    parse_quote_spanned!(at=> {
                        let __byte: u8 = #value;
                        if #name[0] - #name[1] != #size {
                            #name[2 + (#name[0] & #mask)] = __byte;
                            #name[0] += 1;
                            true
                        } else {
                            false
                        }
                    })
                }
                "len" => parse_quote_spanned!(at=> (#name[0] - #name[1])),
                "is_empty" => parse_quote_spanned!(at=> (#name[0] == #name[1])),
                "is_full" => parse_quote_spanned!(at=> (#name[0] - #name[1] == #size)),
                "pop" => {
                    self.fail(&m, "use `if let Some(x) = QUEUE.pop()` or `while let`");
                    return;
                }
                _ => {
                    self.fail(
                        &m.method,
                        "a queue has `push`, `pop`, `len`, `is_empty` and `is_full`",
                    );
                    return;
                }
            };
            return;
        }
        let Expr::Call(c) = e else { return };
        let Expr::Path(p) = &*c.func else { return };
        let mut path = p.path.segments.iter().rev().map(|s| s.ident.to_string());
        let (Some(name), Some(module)) = (path.next(), path.next()) else {
            return;
        };
        if module != "host" {
            return;
        }
        let at = c.span();
        match name.as_str() {
            "poll" | "serve" => {
                if self.within {
                    self.fail(at, "a command can't wait for another one");
                }
                self.takes.push(at);
                let serve = syn::Ident::new(SERVE, at);
                *e = if name == "poll" {
                    parse_quote_spanned!(at=> if host::command_pending() { #serve(); })
                } else {
                    parse_quote_spanned!(at=> { asm!("WAITB WB_DATA_MW_SR_1"); #serve(); })
                };
            }
            "recv" | "try_recv" | "send" | "reply" | "wait_read" => {
                self.mailbox.get_or_insert(at);
            }
            _ => {}
        }
    }
}
