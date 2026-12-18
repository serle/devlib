//! A row's `fails:`: how the function says it failed, read into the form the expansion picks
//! its convention by.

use syn::{Ident, Path};

use super::lists::{word, words};
use crate::value::Value;

/// How a function says it failed.
pub(super) enum Fails {
    /// `never`.
    Never,
    /// `{ code: returned }`, with the answers `except:` lists as news.
    Returned { except: Vec<Ident> },
    /// `{ code: negated_errno, except: [..] }`: a negated code, of which the ones `except:`
    /// lists are news ("call again"), not failures.
    NegatedExcept { except: Vec<Ident> },
    /// `{ code: negated_errno }`.
    NegatedErrno,
    /// `{ code: negative }`: a negative answer is the code itself; zero and positive answers
    /// are news (Vulkan's `VkResult`).
    Negative,
    /// `{ sentinel: -1, code: negated_errno }`: a negated code, or a bare -1 with no reason.
    NegatedOrBare,
    /// `{ sentinel: NULL, code: errno }`.
    NullErrno,
    /// `{ sentinel: -1, code: errno }`.
    MinusOneErrno,
    /// `{ convention: path }`: the family's own.
    Convention(Path),
    /// `{ sentinel: -1 | NULL, code: { library: word } }` or `{ below: 0, code: { library: word } }`:
    /// the reason is in the library's own thread-local word.
    Word { answer: Answer, word: Ident },
    /// `{ sentinel: V, code: none }`: the answer `V`, with no reason.
    Unexplained(Value),
    /// `{ count: 0 }`: a short count is an answer; a refusal takes none.
    Count,
}

/// The answer that says "failed" where the reason is in the library's own word.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Answer {
    /// -1.
    MinusOne,
    /// A null pointer.
    Null,
    /// Any negative number.
    BelowZero,
}

impl Fails {
    /// Whether the form has one failure, `FAILED`, and no code.
    pub fn has_no_code(&self) -> bool {
        matches!(self, Self::Unexplained(_) | Self::Count)
    }
}

/// The thread-local entry a `code: { library: <entry> }` names.
fn library_word(code: Value) -> syn::Result<Ident> {
    let mut b = code.into_block("code")?;
    let name = word(b.require("library", "`code`")?, "library")?;
    b.finish("`code`", "library")?;
    Ok(name)
}

pub(super) fn parse_fails(value: Value) -> syn::Result<Fails> {
    let span = value.span();
    if value.is_word("never") {
        return Ok(Fails::Never);
    }
    let forms = "`fails` is `never`, `{ code: returned }` (with `except: [..]`), \
                 `{ code: negated_errno }` (with `except: [..]`), `{ code: negative }`, \
                 `{ sentinel: -1, code: negated_errno }`, \
                 `{ sentinel: NULL, code: errno }`, \
                 `{ sentinel: -1, code: errno }`, `{ sentinel: -1 | NULL, code: { library: <thread-local> } }`, \
                 `{ below: 0, code: { library: <thread-local> } }`, `{ sentinel: <value>, code: none }`, \
                 `{ count: 0 }` or `{ convention: <path> }`";
    let Value::Block(mut b) = value else {
        return Err(syn::Error::new(span, forms));
    };
    if let Some(path) = b.take("convention") {
        let path = path.into_name("convention")?;
        b.finish("`fails`", "convention")?;
        return Ok(Fails::Convention(path));
    }
    let zero =
        |v: &Value| matches!(v, Value::Int(n) if n.base10_parse::<i64>().is_ok_and(|n| n == 0));
    if let Some(count) = b.take("count") {
        b.finish("`fails`", "count")?;
        return if zero(&count) {
            Ok(Fails::Count)
        } else {
            Err(syn::Error::new(
                count.span(),
                "a refused count takes none: `{ count: 0 }`",
            ))
        };
    }
    let code = b.require("code", "`fails`")?;
    let sentinel = b.take("sentinel");
    let except = b.take("except");
    let below = b.take("below");
    b.finish(
        "`fails`",
        "code, sentinel, below, except, count, convention",
    )?;
    let minus_one =
        |v: &Value| matches!(v, Value::Int(n) if n.base10_parse::<i64>().is_ok_and(|n| n == -1));
    // The reason is in the library's own word.
    if matches!(code, Value::Block(_)) {
        let answer = match (&sentinel, &below, &except) {
            (Some(s), None, None) if s.is_word("NULL") => Answer::Null,
            (Some(s), None, None) if minus_one(s) => Answer::MinusOne,
            (None, Some(b), None) if zero(b) => Answer::BelowZero,
            _ => return Err(syn::Error::new(span, forms)),
        };
        return Ok(Fails::Word {
            answer,
            word: library_word(code)?,
        });
    }
    let code = word(code, "code")?;
    let fails = match (code.to_string().as_str(), sentinel, below) {
        ("returned", None, None) => Fails::Returned {
            except: except
                .map(|v| words(v, "except"))
                .transpose()?
                .unwrap_or_default(),
        },
        ("negated_errno", None, None) if except.is_some() => Fails::NegatedExcept {
            except: except
                .map(|v| words(v, "except"))
                .transpose()?
                .unwrap_or_default(),
        },
        _ if except.is_some() => return Err(syn::Error::new(span, forms)),
        ("negated_errno", None, None) => Fails::NegatedErrno,
        ("negative", None, None) => Fails::Negative,
        ("negated_errno", Some(s), None) if minus_one(&s) => Fails::NegatedOrBare,
        ("errno", Some(s), None) if s.is_word("NULL") => Fails::NullErrno,
        ("errno", Some(s), None) if minus_one(&s) => Fails::MinusOneErrno,
        ("none", Some(s), None) => Fails::Unexplained(s),
        _ => return Err(syn::Error::new(span, forms)),
    };
    Ok(fails)
}
