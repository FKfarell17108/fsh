//! Lexer and parser (port of parser.ts).
//!
//! Grammar: `|`, `&&`, `||`, `;`, `&`, `>`, `>>`, `<`.
//!
//! Deliberate differences from the TypeScript version:
//! - Variables are kept as segments and expanded when the command runs, so
//!   `false; echo $?` prints 1 (TS expands the whole line before running it).
//! - Single quotes are literal; `\$` escapes a dollar sign.
//! - Inside double quotes a backslash only escapes `$`, `` ` ``, `"` and `\`,
//!   so `printf "a\nb"` keeps its `\n`.
//! - `cmd1 & cmd2` runs both (TS silently drops `cmd2`).
//! - A leading `~` or `~/` in an unquoted word expands to `$HOME`.

#[derive(Debug, Clone, PartialEq)]
pub enum Seg {
    Lit(String),
    /// Variable name, or `?` for the last exit status.
    Var(String),
    Home,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub segs: Vec<Seg>,
    /// True when any part of the word was quoted, so an empty result is kept.
    pub quoted: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RedirOp {
    Out,
    Append,
    In,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Redirect {
    pub op: RedirOp,
    pub file: Word,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub words: Vec<Word>,
    pub redirects: Vec<Redirect>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pipeline {
    pub commands: Vec<Command>,
    pub background: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Statement {
    Pipeline(Pipeline),
    And(Box<Statement>, Box<Statement>),
    Or(Box<Statement>, Box<Statement>),
    Seq(Box<Statement>, Box<Statement>),
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(Word),
    Pipe,
    And,
    Or,
    Semi,
    Amp,
    Redir(RedirOp),
}

struct WordBuilder {
    segs: Vec<Seg>,
    lit: String,
    quoted: bool,
}

impl WordBuilder {
    fn flush(&mut self) {
        if !self.lit.is_empty() {
            self.segs.push(Seg::Lit(std::mem::take(&mut self.lit)));
        }
    }

    fn is_empty(&self) -> bool {
        self.segs.is_empty() && self.lit.is_empty() && !self.quoted
    }
}

fn is_delim(c: char) -> bool {
    matches!(c, ' ' | '\t' | '|' | '>' | '<' | ';' | '&')
}

/// Parses a `$...` reference starting at `chars[i] == '$'`. Returns the new index.
fn parse_var(chars: &[char], i: usize, w: &mut WordBuilder) -> usize {
    let next = chars.get(i + 1).copied();
    match next {
        Some('?') => {
            w.flush();
            w.segs.push(Seg::Var("?".to_string()));
            i + 2
        }
        Some(c) if c == '_' || c.is_ascii_alphabetic() => {
            let mut j = i + 1;
            let mut name = String::new();
            while j < chars.len() && (chars[j] == '_' || chars[j].is_ascii_alphanumeric()) {
                name.push(chars[j]);
                j += 1;
            }
            w.flush();
            w.segs.push(Seg::Var(name));
            j
        }
        _ => {
            w.lit.push('$');
            i + 1
        }
    }
}

fn tokenize(input: &str) -> Vec<Token> {
    let chars: Vec<char> = input.chars().collect();
    let n = chars.len();
    let mut tokens = Vec::new();
    let mut i = 0;

    while i < n {
        let ch = chars[i];
        let next = chars.get(i + 1).copied();

        if ch == ' ' || ch == '\t' {
            i += 1;
            continue;
        }
        if ch == '&' && next == Some('&') {
            tokens.push(Token::And);
            i += 2;
            continue;
        }
        if ch == '|' && next == Some('|') {
            tokens.push(Token::Or);
            i += 2;
            continue;
        }
        if ch == '>' && next == Some('>') {
            tokens.push(Token::Redir(RedirOp::Append));
            i += 2;
            continue;
        }
        match ch {
            '>' => {
                tokens.push(Token::Redir(RedirOp::Out));
                i += 1;
                continue;
            }
            '<' => {
                tokens.push(Token::Redir(RedirOp::In));
                i += 1;
                continue;
            }
            '|' => {
                tokens.push(Token::Pipe);
                i += 1;
                continue;
            }
            ';' => {
                tokens.push(Token::Semi);
                i += 1;
                continue;
            }
            '&' => {
                tokens.push(Token::Amp);
                i += 1;
                continue;
            }
            _ => {}
        }

        let mut w = WordBuilder {
            segs: Vec::new(),
            lit: String::new(),
            quoted: false,
        };

        while i < n {
            let c = chars[i];

            if c == '\\' {
                if i + 1 < n {
                    w.lit.push(chars[i + 1]);
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }

            if c == '"' {
                w.quoted = true;
                i += 1;
                while i < n && chars[i] != '"' {
                    if chars[i] == '\\'
                        && i + 1 < n
                        && matches!(chars[i + 1], '$' | '`' | '"' | '\\')
                    {
                        w.lit.push(chars[i + 1]);
                        i += 2;
                    } else if chars[i] == '$' {
                        i = parse_var(&chars, i, &mut w);
                    } else {
                        w.lit.push(chars[i]);
                        i += 1;
                    }
                }
                i += 1;
                continue;
            }

            if c == '\'' {
                w.quoted = true;
                i += 1;
                while i < n && chars[i] != '\'' {
                    w.lit.push(chars[i]);
                    i += 1;
                }
                i += 1;
                continue;
            }

            if is_delim(c) {
                break;
            }

            if c == '$' {
                i = parse_var(&chars, i, &mut w);
                continue;
            }

            if c == '~' && w.is_empty() {
                let after = chars.get(i + 1).copied();
                if after.is_none() || after == Some('/') || after.map(is_delim) == Some(true) {
                    w.segs.push(Seg::Home);
                    i += 1;
                    continue;
                }
            }

            w.lit.push(c);
            i += 1;
        }

        w.flush();
        if !w.segs.is_empty() || w.quoted {
            tokens.push(Token::Word(Word {
                segs: w.segs,
                quoted: w.quoted,
            }));
        }
    }

    tokens
}

struct Parser {
    tokens: Vec<Token>,
    pos: usize,
    /// Set when the pipeline just parsed ended with `&`.
    last_was_amp: bool,
}

impl Parser {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.pos)
    }

    fn parse_statement(&mut self) -> Option<Statement> {
        let mut left = self.parse_and_or()?;

        loop {
            if self.peek() == Some(&Token::Semi) {
                self.pos += 1;
            } else if !(self.last_was_amp && self.peek().is_some()) {
                break;
            }
            match self.parse_and_or() {
                Some(right) => left = Statement::Seq(Box::new(left), Box::new(right)),
                None => break,
            }
        }

        Some(left)
    }

    fn parse_and_or(&mut self) -> Option<Statement> {
        let mut left = self.parse_pipeline()?;

        loop {
            match self.peek() {
                Some(Token::And) => {
                    self.pos += 1;
                    match self.parse_pipeline() {
                        Some(right) => left = Statement::And(Box::new(left), Box::new(right)),
                        None => break,
                    }
                }
                Some(Token::Or) => {
                    self.pos += 1;
                    match self.parse_pipeline() {
                        Some(right) => left = Statement::Or(Box::new(left), Box::new(right)),
                        None => break,
                    }
                }
                _ => break,
            }
        }

        Some(left)
    }

    fn parse_pipeline(&mut self) -> Option<Statement> {
        self.last_was_amp = false;
        let first = self.parse_command()?;
        let mut commands = vec![first];

        while self.peek() == Some(&Token::Pipe) {
            self.pos += 1;
            if let Some(cmd) = self.parse_command() {
                commands.push(cmd);
            }
        }

        let mut background = false;
        if self.peek() == Some(&Token::Amp) {
            self.pos += 1;
            background = true;
            self.last_was_amp = true;
        }

        Some(Statement::Pipeline(Pipeline {
            commands,
            background,
        }))
    }

    fn parse_command(&mut self) -> Option<Command> {
        let mut words = Vec::new();
        let mut redirects = Vec::new();

        loop {
            match self.peek().cloned() {
                Some(Token::Word(w)) => {
                    self.pos += 1;
                    words.push(w);
                }
                Some(Token::Redir(op)) => {
                    self.pos += 1;
                    if let Some(Token::Word(file)) = self.peek().cloned() {
                        self.pos += 1;
                        redirects.push(Redirect { op, file });
                    }
                }
                _ => break,
            }
        }

        if words.is_empty() {
            return None;
        }

        Some(Command { words, redirects })
    }
}

pub fn parse_input(input: &str) -> Option<Statement> {
    let tokens = tokenize(input);
    if tokens.is_empty() {
        return None;
    }
    let mut parser = Parser {
        tokens,
        pos: 0,
        last_was_amp: false,
    };
    parser.parse_statement()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(s: &str) -> Word {
        Word {
            segs: vec![Seg::Lit(s.to_string())],
            quoted: false,
        }
    }

    fn words(input: &str) -> Vec<Word> {
        match parse_input(input) {
            Some(Statement::Pipeline(p)) => p.commands[0].words.clone(),
            other => panic!("unexpected parse: {:?}", other),
        }
    }

    #[test]
    fn plain_words() {
        assert_eq!(words("echo hi there"), vec![lit("echo"), lit("hi"), lit("there")]);
    }

    #[test]
    fn single_quotes_are_literal() {
        let w = words("echo '$HOME'");
        assert_eq!(w[1].segs, vec![Seg::Lit("$HOME".to_string())]);
        assert!(w[1].quoted);
    }

    #[test]
    fn double_quotes_expand_and_keep_backslash_n() {
        let w = words(r#"printf "a\n$X""#);
        assert_eq!(
            w[1].segs,
            vec![Seg::Lit("a\\n".to_string()), Seg::Var("X".to_string())]
        );
    }

    #[test]
    fn escaped_dollar_is_literal() {
        let w = words(r"echo \$HOME");
        assert_eq!(w[1].segs, vec![Seg::Lit("$HOME".to_string())]);
    }

    #[test]
    fn exit_status_var() {
        let w = words("echo code=$?");
        assert_eq!(
            w[1].segs,
            vec![Seg::Lit("code=".to_string()), Seg::Var("?".to_string())]
        );
    }

    #[test]
    fn tilde_only_at_word_start() {
        assert_eq!(words("cd ~")[1].segs, vec![Seg::Home]);
        assert_eq!(
            words("cat ~/x")[1].segs,
            vec![Seg::Home, Seg::Lit("/x".to_string())]
        );
        assert_eq!(words("echo a~")[1].segs, vec![Seg::Lit("a~".to_string())]);
        assert_eq!(words("echo ~user")[1].segs, vec![Seg::Lit("~user".to_string())]);
    }

    #[test]
    fn empty_quotes_make_an_empty_word() {
        let w = words("echo ''");
        assert_eq!(w.len(), 2);
        assert!(w[1].segs.is_empty() && w[1].quoted);
    }

    #[test]
    fn operators() {
        let s = parse_input("a | b && c || d ; e").unwrap();
        match s {
            Statement::Seq(left, right) => {
                assert!(matches!(*left, Statement::Or(_, _)));
                assert!(matches!(*right, Statement::Pipeline(_)));
            }
            other => panic!("unexpected: {:?}", other),
        }
    }

    #[test]
    fn redirects() {
        match parse_input("sort < in.txt >> out.txt").unwrap() {
            Statement::Pipeline(p) => {
                let c = &p.commands[0];
                assert_eq!(c.words, vec![lit("sort")]);
                assert_eq!(c.redirects.len(), 2);
                assert_eq!(c.redirects[0].op, RedirOp::In);
                assert_eq!(c.redirects[1].op, RedirOp::Append);
            }
            other => panic!("unexpected: {:?}", other),
        }
    }

    #[test]
    fn command_after_background_is_kept() {
        match parse_input("sleep 1 & echo hi").unwrap() {
            Statement::Seq(left, right) => {
                match *left {
                    Statement::Pipeline(p) => assert!(p.background),
                    other => panic!("unexpected: {:?}", other),
                }
                match *right {
                    Statement::Pipeline(p) => assert!(!p.background),
                    other => panic!("unexpected: {:?}", other),
                }
            }
            other => panic!("unexpected: {:?}", other),
        }
    }

    #[test]
    fn empty_input() {
        assert!(parse_input("   ").is_none());
        assert!(parse_input("| x").is_none());
    }
}
