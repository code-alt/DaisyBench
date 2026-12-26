//! A minimal reader for KiCad's S-expressions.

/// Real netlists nest about six levels deep. The limit keeps recursive
/// operations on the tree, such as dropping it, from exhausting the stack.
const MAX_DEPTH: usize = 128;

/// An atom or a list.
#[derive(Debug, Clone, PartialEq)]
pub enum Sexpr {
    Atom(String),
    List(Vec<Sexpr>),
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("line {line}: {message}")]
pub struct SyntaxError {
    pub line: usize,
    pub message: &'static str,
}

impl Sexpr {
    pub fn parse(text: &str) -> Result<Self, SyntaxError> {
        let mut open: Vec<Vec<Sexpr>> = Vec::new();
        let mut root = None;
        let mut line = 1;
        let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();

        while let Some(c) = chars.next() {
            let error = |message| SyntaxError { line, message };
            let finished = match c {
                '\n' => {
                    line += 1;
                    continue;
                }
                c if c.is_whitespace() => continue,
                '(' => {
                    if root.is_some() {
                        return Err(error("unexpected text after the end"));
                    }
                    if open.len() == MAX_DEPTH {
                        return Err(error("nested too deeply"));
                    }
                    open.push(Vec::new());
                    continue;
                }
                ')' => Sexpr::List(open.pop().ok_or_else(|| error("unmatched )"))?),
                '"' => {
                    let start = error("this string is never closed");
                    let mut value = String::new();
                    loop {
                        match chars.next().ok_or_else(|| start.clone())? {
                            '"' => break,
                            '\\' => match chars.next().ok_or_else(|| start.clone())? {
                                'n' => value.push('\n'),
                                't' => value.push('\t'),
                                'r' => value.push('\r'),
                                other => value.push(other),
                            },
                            c => {
                                line += usize::from(c == '\n');
                                value.push(c);
                            }
                        }
                    }
                    Sexpr::Atom(value)
                }
                c => {
                    let mut value = String::from(c);
                    while let Some(c) =
                        chars.next_if(|c| !c.is_whitespace() && !matches!(c, '(' | ')' | '"'))
                    {
                        value.push(c);
                    }
                    Sexpr::Atom(value)
                }
            };
            match open.last_mut() {
                Some(parent) => parent.push(finished),
                None if root.is_none() && matches!(finished, Sexpr::List(_)) => {
                    root = Some(finished);
                }
                None => {
                    let message = "expected a single parenthesised expression";
                    return Err(SyntaxError { line, message });
                }
            }
        }

        let message = if open.is_empty() {
            "the file is empty"
        } else {
            "missing )"
        };
        match root {
            Some(root) if open.is_empty() => Ok(root),
            _ => Err(SyntaxError { line, message }),
        }
    }

    pub fn as_atom(&self) -> Option<&str> {
        match self {
            Sexpr::Atom(s) => Some(s),
            Sexpr::List(_) => None,
        }
    }

    pub fn items(&self) -> &[Sexpr] {
        match self {
            Sexpr::Atom(_) => &[],
            Sexpr::List(items) => items,
        }
    }

    /// The first item of a list, which names it.
    pub fn name(&self) -> Option<&str> {
        self.items().first()?.as_atom()
    }

    /// Child lists called `name`.
    pub fn children<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a Sexpr> {
        self.items()
            .iter()
            .filter(move |item| item.name() == Some(name))
    }

    pub fn child<'a>(&'a self, name: &'a str) -> Option<&'a Sexpr> {
        self.children(name).next()
    }

    /// The value of a `(name value)` child.
    pub fn value<'a>(&'a self, name: &'a str) -> Option<&'a str> {
        self.child(name)?.items().get(1)?.as_atom()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_nested_lists_and_strings() {
        let parsed = Sexpr::parse("(net (code 1) (name \"a \\\"b\\\" (c)\"))").unwrap();
        assert_eq!(parsed.name(), Some("net"));
        assert_eq!(parsed.value("code"), Some("1"));
        assert_eq!(parsed.value("name"), Some("a \"b\" (c)"));
        assert_eq!(parsed.value("missing"), None);
    }

    #[test]
    fn reports_the_line_of_a_mistake() {
        let line = |text| Sexpr::parse(text).unwrap_err().line;
        assert_eq!(line("(a\n(b)\n"), 3);
        assert_eq!(line("(a)\n)"), 2);
        assert_eq!(line("(a\n\"open\n"), 2);
        assert_eq!(line(""), 1);
        assert_eq!(line("(a)\n(b)"), 2);
        assert_eq!(line("atom"), 1);
    }

    #[test]
    fn limits_nesting() {
        let nested = |depth| "(".repeat(depth) + &")".repeat(depth);
        assert!(Sexpr::parse(&nested(MAX_DEPTH)).is_ok());
        let error = Sexpr::parse(&nested(MAX_DEPTH + 1)).unwrap_err();
        assert_eq!(error.message, "nested too deeply");
    }
}
