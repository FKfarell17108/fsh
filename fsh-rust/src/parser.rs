//! Lexer and parser (port of parser.ts).
//!
//! Grammar: `|`, `&&`, `||`, `;`, `&`, redirects (`>`, `>>`, `<`, `2>`, `2>>`,
//! `2>&1`, `>&2`, `&>`, `&>>`), `NAME=value` prefixes, `$(command)` and
//! backticks, `${NAME}` and `${NAME:-default}`, wildcards (`*`, `?`, `[...]`)
//! and `#` comments.
//!
//! Deliberate differences from the TypeScript version:
//! - Variables are kept as segments and expanded when the command runs, so
//!   `false; echo $?` prints 1 (TS expands the whole line before running it).
//! - Single quotes are literal; `\$` escapes a dollar sign.
//! - Inside double quotes a backslash only escapes `$`, `` ` ``, `"` and `\`,
//!   so `printf "a\nb"` keeps its `\n`.
//! - `cmd1 & cmd2` runs both (TS silently drops `cmd2`).
//! - A leading `~` or `~/` in an unquoted word expands to `$HOME`.
//! - A line that cannot be parsed (a quote that is never closed, `a |`,
//!   `echo >`) is reported as a syntax error and nothing runs. TS runs
//!   whatever part of the line it understood.

#[derive(Debug, Clone, PartialEq)]
pub enum Seg {
    Lit(String),
    /// Variable name, or `?` (last exit status), `$` (shell pid), `!` (last
    /// background pid).
    Var(String),
    /// `${NAME:-default}`: the variable, or the text when it is unset or empty.
    VarOr(String, String),
    Home,
    /// An unquoted `*`, `?` or `[`, which may match file names.
    Wild(char),
    /// `$(command)` or backticks. The flag is true inside double quotes, where
    /// the output stays one word.
    Cmd(String, bool),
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
    /// `N>&M`: make descriptor N go where descriptor M goes.
    DupOut(i32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Redirect {
    pub op: RedirOp,
    /// The descriptor being redirected: 0, 1 or 2.
    pub fd: i32,
    /// The target file; empty for `DupOut`.
    pub file: Word,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    /// `NAME=value` prefixes, in order.
    pub assigns: Vec<(String, Word)>,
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
    /// A redirect and the descriptor it applies to.
    Redir(RedirOp, i32),
    /// `&>` (false) or `&>>` (true): stdout and stderr to one file.
    RedirBoth(bool),
}

struct WordBuilder {
    segs: Vec<Seg>,
    lit: String,
    quoted: bool,
    /// The closing character a quote or substitution in this word is still
    /// waiting for at the end of the line.
    unclosed: Option<char>,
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

fn is_name_start(c: char) -> bool {
    c == '_' || c.is_ascii_alphabetic()
}

fn is_name_char(c: char) -> bool {
    c == '_' || c.is_ascii_alphanumeric()
}

fn is_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().map(is_name_start) == Some(true) && chars.all(is_name_char)
}

/// Finds the `)` that closes a `$(` whose contents start at `start`, skipping
/// quoted text and nested parentheses.
fn matching_paren(chars: &[char], start: usize) -> Option<usize> {
    let mut depth = 1;
    let mut i = start;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '\'' => {
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    i += 1;
                }
            }
            '"' => {
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Parses a `$...` reference starting at `chars[i] == '$'`. Returns the new
/// index. `quoted` is true inside double quotes.
fn parse_var(chars: &[char], i: usize, w: &mut WordBuilder, quoted: bool) -> usize {
    let next = chars.get(i + 1).copied();
    match next {
        Some(c @ ('?' | '$' | '!' | '#' | '@' | '*' | '0'..='9')) => {
            w.flush();
            w.segs.push(Seg::Var(c.to_string()));
            i + 2
        }
        Some('(') => match matching_paren(chars, i + 2) {
            Some(end) => {
                w.flush();
                w.segs.push(Seg::Cmd(chars[i + 2..end].iter().collect(), quoted));
                end + 1
            }
            None => {
                w.unclosed.get_or_insert(')');
                chars.len()
            }
        },
        Some('{') => {
            let close = chars[i + 2..].iter().position(|&c| c == '}').map(|p| i + 2 + p);
            let inner: Option<String> = close.map(|end| chars[i + 2..end].iter().collect());
            let seg = inner.as_deref().and_then(|text| match text.split_once(":-") {
                Some((name, default)) if is_name(name) => {
                    Some(Seg::VarOr(name.to_string(), default.to_string()))
                }
                None if is_name(text) => Some(Seg::Var(text.to_string())),
                None if !text.is_empty() && text.chars().all(|c| c.is_ascii_digit()) => {
                    let n = text.trim_start_matches('0');
                    Some(Seg::Var(if n.is_empty() { "0" } else { n }.to_string()))
                }
                _ => None,
            });
            match (seg, close) {
                (Some(seg), Some(end)) => {
                    w.flush();
                    w.segs.push(seg);
                    end + 1
                }
                // Anything fancier (`${x%.*}`, `${#x}`) is left as typed.
                _ => {
                    w.lit.push('$');
                    i + 1
                }
            }
        }
        Some(c) if is_name_start(c) => {
            let mut j = i + 1;
            let mut name = String::new();
            while j < chars.len() && is_name_char(chars[j]) {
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

/// Parses a backtick substitution starting at `chars[i] == '`'`. Returns the
/// new index.
fn parse_backticks(chars: &[char], i: usize, w: &mut WordBuilder, quoted: bool) -> usize {
    match chars[i + 1..].iter().position(|&c| c == '`') {
        Some(len) => {
            w.flush();
            w.segs.push(Seg::Cmd(chars[i + 1..i + 1 + len].iter().collect(), quoted));
            i + len + 2
        }
        None => {
            w.unclosed.get_or_insert('`');
            chars.len()
        }
    }
}

/// Reads a redirect operator at `chars[i]`, which is `>` or `<`. `fd` is the
/// descriptor written before it, if any. Returns the token and the new index.
fn redirect_token(chars: &[char], i: usize, fd: Option<i32>) -> (Token, usize) {
    if chars[i] == '<' {
        return (Token::Redir(RedirOp::In, 0), i + 1);
    }
    let fd = fd.unwrap_or(1);
    match (chars.get(i + 1).copied(), chars.get(i + 2).copied()) {
        (Some('>'), _) => (Token::Redir(RedirOp::Append, fd), i + 2),
        (Some('&'), Some(target @ ('1' | '2'))) => {
            (Token::Redir(RedirOp::DupOut(target as i32 - '0' as i32), fd), i + 3)
        }
        _ => (Token::Redir(RedirOp::Out, fd), i + 1),
    }
}

fn tokenize(input: &str) -> Result<Vec<Token>, String> {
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
        // A `#` where a word would start begins a comment.
        if ch == '#' {
            break;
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
        if ch == '&' && next == Some('>') {
            let append = chars.get(i + 2) == Some(&'>');
            tokens.push(Token::RedirBoth(append));
            i += if append { 3 } else { 2 };
            continue;
        }
        // `2>file`, `2>>file`, `2>&1`, `1>&2`: a descriptor right before `>`.
        if matches!(ch, '1' | '2') && next == Some('>') {
            let (token, after) = redirect_token(&chars, i + 1, Some(ch as i32 - '0' as i32));
            tokens.push(token);
            i = after;
            continue;
        }
        match ch {
            '>' | '<' => {
                let (token, after) = redirect_token(&chars, i, None);
                tokens.push(token);
                i = after;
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
            unclosed: None,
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
                        i = parse_var(&chars, i, &mut w, true);
                    } else if chars[i] == '`' {
                        i = parse_backticks(&chars, i, &mut w, true);
                    } else {
                        w.lit.push(chars[i]);
                        i += 1;
                    }
                }
                if i >= n {
                    w.unclosed.get_or_insert('"');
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
                if i >= n {
                    w.unclosed.get_or_insert('\'');
                }
                i += 1;
                continue;
            }

            if is_delim(c) {
                break;
            }

            if c == '$' {
                i = parse_var(&chars, i, &mut w, false);
                continue;
            }

            if c == '`' {
                i = parse_backticks(&chars, i, &mut w, false);
                continue;
            }

            if matches!(c, '*' | '?' | '[') {
                w.flush();
                w.segs.push(Seg::Wild(c));
                i += 1;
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

        if let Some(closing) = w.unclosed {
            return Err(format!("syntax error: missing closing {}", closing));
        }
        w.flush();
        if !w.segs.is_empty() || w.quoted {
            tokens.push(Token::Word(Word {
                segs: w.segs,
                quoted: w.quoted,
            }));
        }
    }

    Ok(tokens)
}

/// Splits `NAME=value` into the name and the value word. Only a word that
/// starts with a plain name and `=` counts.
fn split_assignment(word: &Word) -> Option<(String, Word)> {
    let Some(Seg::Lit(first)) = word.segs.first() else {
        return None;
    };
    let (name, rest) = first.split_once('=')?;
    if !is_name(name) {
        return None;
    }
    let mut segs = Vec::new();
    // `NAME=~/dir` expands the tilde, as it does at the start of a word.
    match rest.strip_prefix('~') {
        Some(after) if !word.quoted && (after.is_empty() || after.starts_with('/')) => {
            segs.push(Seg::Home);
            if !after.is_empty() {
                segs.push(Seg::Lit(after.to_string()));
            }
        }
        _ if !rest.is_empty() => segs.push(Seg::Lit(rest.to_string())),
        _ => {}
    }
    segs.extend(word.segs[1..].iter().cloned());
    // The value may be empty (`NAME=`), so it always counts as a word.
    Some((name.to_string(), Word { segs, quoted: true }))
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

    /// The error for a token that cannot appear where the parser is.
    fn unexpected(&self) -> String {
        let text = match self.peek() {
            None => return "syntax error: unexpected end of line".to_string(),
            Some(Token::Pipe) => "|",
            Some(Token::And) => "&&",
            Some(Token::Or) => "||",
            Some(Token::Semi) => ";",
            Some(Token::Amp) => "&",
            Some(Token::Redir(RedirOp::In, _)) => "<",
            Some(Token::Redir(RedirOp::Append, _)) => ">>",
            Some(Token::Redir(_, _)) => ">",
            Some(Token::RedirBoth(_)) => "&>",
            Some(Token::Word(_)) => "word",
        };
        format!("syntax error near unexpected token `{}'", text)
    }

    fn parse_statement(&mut self) -> Result<Statement, String> {
        let mut left = self.parse_and_or()?;

        loop {
            if self.peek() == Some(&Token::Semi) {
                self.pos += 1;
            } else if !self.last_was_amp {
                break;
            }
            // A trailing `;` or `&` ends the line.
            if self.peek().is_none() {
                break;
            }
            let right = self.parse_and_or()?;
            left = Statement::Seq(Box::new(left), Box::new(right));
        }

        if self.peek().is_some() {
            return Err(self.unexpected());
        }
        Ok(left)
    }

    fn parse_and_or(&mut self) -> Result<Statement, String> {
        let mut left = self.parse_pipeline()?;

        loop {
            match self.peek() {
                Some(Token::And) => {
                    self.pos += 1;
                    let right = self.parse_pipeline()?;
                    left = Statement::And(Box::new(left), Box::new(right));
                }
                Some(Token::Or) => {
                    self.pos += 1;
                    let right = self.parse_pipeline()?;
                    left = Statement::Or(Box::new(left), Box::new(right));
                }
                _ => break,
            }
        }

        Ok(left)
    }

    /// A command, which must be there: after `|`, `&&`, `||` and `;`, and at
    /// the start of the line.
    fn required_command(&mut self) -> Result<Command, String> {
        match self.parse_command()? {
            Some(cmd) => Ok(cmd),
            None => Err(self.unexpected()),
        }
    }

    fn parse_pipeline(&mut self) -> Result<Statement, String> {
        self.last_was_amp = false;
        let mut commands = vec![self.required_command()?];

        while self.peek() == Some(&Token::Pipe) {
            self.pos += 1;
            commands.push(self.required_command()?);
        }

        let mut background = false;
        if self.peek() == Some(&Token::Amp) {
            self.pos += 1;
            background = true;
            self.last_was_amp = true;
        }

        Ok(Statement::Pipeline(Pipeline {
            commands,
            background,
        }))
    }

    fn parse_command(&mut self) -> Result<Option<Command>, String> {
        let mut assigns = Vec::new();
        let mut words = Vec::new();
        let mut redirects = Vec::new();
        let empty = Word { segs: Vec::new(), quoted: false };

        loop {
            match self.peek().cloned() {
                Some(Token::Word(w)) => {
                    self.pos += 1;
                    // `NAME=value` only counts before the command name.
                    match split_assignment(&w) {
                        Some(assign) if words.is_empty() => assigns.push(assign),
                        _ => words.push(w),
                    }
                }
                Some(Token::Redir(op, fd)) => {
                    self.pos += 1;
                    if matches!(op, RedirOp::DupOut(_)) {
                        redirects.push(Redirect { op, fd, file: empty.clone() });
                    } else if let Some(Token::Word(file)) = self.peek().cloned() {
                        self.pos += 1;
                        redirects.push(Redirect { op, fd, file });
                    } else {
                        // A redirect needs a file name after it.
                        return Err(self.unexpected());
                    }
                }
                Some(Token::RedirBoth(append)) => {
                    self.pos += 1;
                    if let Some(Token::Word(file)) = self.peek().cloned() {
                        self.pos += 1;
                        let op = if append { RedirOp::Append } else { RedirOp::Out };
                        redirects.push(Redirect { op, fd: 1, file });
                        redirects.push(Redirect { op: RedirOp::DupOut(1), fd: 2, file: empty.clone() });
                    } else {
                        return Err(self.unexpected());
                    }
                }
                _ => break,
            }
        }

        if words.is_empty() && assigns.is_empty() && redirects.is_empty() {
            return Ok(None);
        }

        Ok(Some(Command { assigns, words, redirects }))
    }
}

/// Parses one line. `Ok(None)` is a line with nothing to run (blank, or only
/// a comment); `Err` is the message for a line that is not valid.
pub fn parse(input: &str) -> Result<Option<Statement>, String> {
    let tokens = tokenize(input)?;
    if tokens.is_empty() {
        return Ok(None);
    }
    let mut parser = Parser {
        tokens,
        pos: 0,
        last_was_amp: false,
    };
    parser.parse_statement().map(Some)
}

/// Byte index of the `#` that starts a comment in `line`, if there is one:
/// a `#` outside quotes where a word would begin.
pub fn comment_start(line: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    let mut word_start = true;
    let mut chars = line.char_indices();
    while let Some((i, c)) = chars.next() {
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                }
            }
            Some(_) => {
                if c == '\\' {
                    chars.next();
                } else if c == '"' {
                    quote = None;
                }
            }
            None => match c {
                '#' if word_start => return Some(i),
                '\\' => {
                    chars.next();
                }
                '\'' | '"' => quote = Some(c),
                _ => {}
            },
        }
        word_start = quote.is_none() && matches!(c, ' ' | '\t' | ';' | '|' | '&');
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_input(input: &str) -> Option<Statement> {
        parse(input).ok().flatten()
    }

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

    fn command(input: &str) -> Command {
        match parse_input(input) {
            Some(Statement::Pipeline(p)) => p.commands[0].clone(),
            other => panic!("unexpected parse: {:?}", other),
        }
    }

    #[test]
    fn wildcards_only_outside_quotes() {
        assert_eq!(
            words("ls *.rs")[1].segs,
            vec![Seg::Wild('*'), Seg::Lit(".rs".to_string())]
        );
        assert_eq!(words("ls '*.rs'")[1].segs, vec![Seg::Lit("*.rs".to_string())]);
        assert_eq!(words(r"ls \*.rs")[1].segs, vec![Seg::Lit("*.rs".to_string())]);
        assert_eq!(
            words("ls a?[bc]")[1].segs,
            vec![
                Seg::Lit("a".to_string()),
                Seg::Wild('?'),
                Seg::Wild('['),
                Seg::Lit("bc]".to_string())
            ]
        );
    }

    #[test]
    fn comments() {
        assert_eq!(words("echo a # b c"), vec![lit("echo"), lit("a")]);
        assert_eq!(words("echo a#b"), vec![lit("echo"), lit("a#b")]);
        assert_eq!(words("echo '# no'").len(), 2);
        assert!(parse_input("# only a comment").is_none());
    }

    #[test]
    fn braces_and_defaults() {
        assert_eq!(
            words("echo ${HOME}x")[1].segs,
            vec![Seg::Var("HOME".to_string()), Seg::Lit("x".to_string())]
        );
        assert_eq!(
            words("echo ${A:-b c}")[1].segs,
            vec![Seg::VarOr("A".to_string(), "b c".to_string())]
        );
        assert_eq!(words("echo $$")[1].segs, vec![Seg::Var("$".to_string())]);
        assert_eq!(words("echo $!")[1].segs, vec![Seg::Var("!".to_string())]);
        assert_eq!(words("echo $0")[1].segs, vec![Seg::Var("0".to_string())]);
        assert_eq!(
            words("echo $12")[1].segs,
            vec![Seg::Var("1".to_string()), Seg::Lit("2".to_string())]
        );
        assert_eq!(words("echo ${12}")[1].segs, vec![Seg::Var("12".to_string())]);
        assert_eq!(words("echo $#")[1].segs, vec![Seg::Var("#".to_string())]);
        assert_eq!(words("echo \"$@\"")[1].segs, vec![Seg::Var("@".to_string())]);
        // Forms that are not supported stay as typed.
        assert_eq!(words("echo ${A%x}")[1].segs, vec![Seg::Lit("${A%x}".to_string())]);
    }

    #[test]
    fn command_substitution() {
        assert_eq!(
            words("echo $(ls | wc -l)")[1].segs,
            vec![Seg::Cmd("ls | wc -l".to_string(), false)]
        );
        assert_eq!(
            words(r#"echo "n=$(echo ")")""#)[1].segs,
            vec![Seg::Lit("n=".to_string()), Seg::Cmd(r#"echo ")""#.to_string(), true)]
        );
        assert_eq!(words("echo `pwd`")[1].segs, vec![Seg::Cmd("pwd".to_string(), false)]);
        assert_eq!(
            words("echo $(echo $(pwd))")[1].segs,
            vec![Seg::Cmd("echo $(pwd)".to_string(), false)]
        );
    }

    #[test]
    fn descriptor_redirects() {
        let c = command("make 2> err.txt");
        assert_eq!(c.words, vec![lit("make")]);
        assert_eq!((c.redirects[0].op, c.redirects[0].fd), (RedirOp::Out, 2));

        let c = command("make > out.txt 2>&1");
        assert_eq!((c.redirects[0].op, c.redirects[0].fd), (RedirOp::Out, 1));
        assert_eq!((c.redirects[1].op, c.redirects[1].fd), (RedirOp::DupOut(1), 2));

        let c = command("echo oops >&2");
        assert_eq!((c.redirects[0].op, c.redirects[0].fd), (RedirOp::DupOut(2), 1));

        let c = command("make &>> all.txt");
        assert_eq!((c.redirects[0].op, c.redirects[0].fd), (RedirOp::Append, 1));
        assert_eq!((c.redirects[1].op, c.redirects[1].fd), (RedirOp::DupOut(1), 2));

        // A digit inside a word is not a descriptor.
        let c = command("echo a2> f");
        assert_eq!(c.words, vec![lit("echo"), lit("a2")]);
        assert_eq!(c.redirects[0].fd, 1);
    }

    #[test]
    fn assignments_before_the_command() {
        let c = command(r#"A=1 B="x y" env"#);
        assert_eq!(c.assigns.len(), 2);
        assert_eq!(c.assigns[0].0, "A");
        assert_eq!(c.assigns[1].1.segs, vec![Seg::Lit("x y".to_string())]);
        assert_eq!(c.words, vec![lit("env")]);

        // After the command name it is an ordinary argument.
        let c = command("echo A=1");
        assert!(c.assigns.is_empty());
        assert_eq!(c.words, vec![lit("echo"), lit("A=1")]);

        let c = command("DIR=~/x");
        assert!(c.words.is_empty());
        assert_eq!(c.assigns[0].1.segs, vec![Seg::Home, Seg::Lit("/x".to_string())]);

        // Not a valid name, so it is a command.
        assert!(command("1A=2").assigns.is_empty());
    }

    #[test]
    fn empty_input() {
        assert_eq!(parse("   "), Ok(None));
        assert_eq!(parse("# note"), Ok(None));
    }

    #[test]
    fn syntax_errors() {
        let error = |input: &str| parse(input).unwrap_err();
        assert_eq!(error("| x"), "syntax error near unexpected token `|'");
        assert_eq!(error("a |"), "syntax error: unexpected end of line");
        assert_eq!(error("a | | b"), "syntax error near unexpected token `|'");
        assert_eq!(error("a &&"), "syntax error: unexpected end of line");
        assert_eq!(error("a ; ; b"), "syntax error near unexpected token `;'");
        assert_eq!(error("echo >"), "syntax error: unexpected end of line");
        assert_eq!(error("echo > | x"), "syntax error near unexpected token `|'");
        assert_eq!(error("echo \"open"), "syntax error: missing closing \"");
        assert_eq!(error("echo it's"), "syntax error: missing closing '");
        assert_eq!(error("echo $(pwd"), "syntax error: missing closing )");
        assert_eq!(error("echo `pwd"), "syntax error: missing closing `");
        // A trailing `;` or `&` is fine, and so is a bare redirect.
        assert!(parse("a ;").unwrap().is_some());
        assert!(parse("a &").unwrap().is_some());
        assert!(parse("> f").unwrap().is_some());
    }

    #[test]
    fn finds_comments() {
        assert_eq!(comment_start("echo a # b"), Some(7));
        assert_eq!(comment_start("# all"), Some(0));
        assert_eq!(comment_start("a;#b"), Some(2));
        assert_eq!(comment_start("echo a#b '# c' \"# d\" \\# e"), None);
    }
}
